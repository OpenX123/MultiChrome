param(
    [string]$GpuiExe,
    [string]$TauriExe,
    [int[]]$Counts = @(100, 1000),
    [ValidateRange(1, 25)][int]$Runs = 5,
    [switch]$MeasureSearch,
    [string]$Output
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $Output) { $Output = Join-Path $root '.output/gpui-account-home-benchmark.json' }
$outputPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
$scratch = Join-Path (Split-Path -Parent $outputPath) 'gpui-benchmark-run'
New-Item -ItemType Directory -Path $scratch -Force | Out-Null
$apps = @(
    if ($TauriExe) { @{ Label = 'Tauri'; Path = (Resolve-Path -LiteralPath $TauriExe).Path } }
    if ($GpuiExe) { @{ Label = 'GPUI'; Path = (Resolve-Path -LiteralPath $GpuiExe).Path } }
)
if (-not $apps.Count) { throw 'Specify -GpuiExe, -TauriExe, or both.' }
if (@($Counts | Where-Object { $_ -lt 1 -or $_ -gt 100000 }).Count) {
    throw 'Fixture counts must be between 1 and 100000.'
}

function Get-ProcessTree([int]$rootId) {
    $processes = @(Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId)
    $ids = [System.Collections.Generic.HashSet[int]]::new()
    [void]$ids.Add($rootId)
    do {
        $previous = $ids.Count
        foreach ($item in $processes) {
            if ($ids.Contains([int]$item.ParentProcessId)) { [void]$ids.Add([int]$item.ProcessId) }
        }
    } while ($ids.Count -ne $previous)
    return ,$ids
}

function Get-PrivateWorkingSet($ids) {
    $counters = @(Get-CimInstance Win32_PerfRawData_PerfProc_Process -Property IDProcess, WorkingSetPrivate |
        Where-Object { $ids.Contains([int]$_.IDProcess) })
    if (-not $counters.Count) { throw 'Windows private working-set counters returned no benchmark processes.' }
    return ($counters | Measure-Object -Property WorkingSetPrivate -Sum).Sum
}

function Get-CpuMilliseconds($ids) {
    $processes = @(Get-Process -Id @($ids) -ErrorAction SilentlyContinue)
    $cpu = 0.0
    foreach ($process in $processes) {
        try { $cpu += $process.TotalProcessorTime.TotalMilliseconds } catch { }
    }
    return $cpu
}

function Read-Number([string]$value) {
    return [double]::Parse($value.Trim(), [Globalization.CultureInfo]::InvariantCulture)
}

function Invoke-Search([string]$queryFile, [string]$metricsFile) {
    $search = [ordered]@{ latencyMs = $null; visibleRows = $null; error = $null }
    [IO.File]::WriteAllText($queryFile, 'account0001')
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($clock.Elapsed.TotalSeconds -lt 5) {
        if (Test-Path -LiteralPath $metricsFile -PathType Leaf) {
            $metrics = Get-Content -LiteralPath $metricsFile
            $latency = $metrics | Where-Object { $_ -like 'search=*' } | Select-Object -Last 1
            $visible = $metrics | Where-Object { $_ -like 'visible=*' } | Select-Object -Last 1
            if ($latency -match '^search=(\d+(?:\.\d+)?)(?:\s+visible=(\d+))?$') {
                $search.latencyMs = Read-Number $Matches[1]
                if ($Matches[2]) { $search.visibleRows = [int]$Matches[2] }
            }
            if ($visible) { $search.visibleRows = [int](Read-Number ($visible.Substring(8))) }
            if ($null -ne $search.latencyMs -and $search.visibleRows -eq 1) { return $search }
        }
        Start-Sleep -Milliseconds 25
    }
    $search.error = 'The expected one-row search metric was not emitted.'
    return $search
}

function Invoke-Trial($app, [int]$count, [int]$attempt, [bool]$searchEnabled) {
    $prefix = "$($app.Label.ToLowerInvariant())-$count-$attempt"
    $ready = Join-Path $scratch "$prefix-ready.txt"
    $metrics = Join-Path $scratch "$prefix-metrics.txt"
    $query = Join-Path $scratch "$prefix-query.txt"
    foreach ($file in @($ready, $metrics, $query)) {
        if (Test-Path -LiteralPath $file -PathType Leaf) { Remove-Item -LiteralPath $file }
    }
    $arguments = @('--fixture', "$count", '--ready-file', "`"$ready`"", '--metrics-file', "`"$metrics`"")
    if ($searchEnabled) { $arguments += @('--query-file', "`"$query`"") }
    if ($app.Label -eq 'Tauri') {
        $data = Join-Path $scratch 'webview-data'
        $arguments += @('--webview-data', "`"$data`"")
    }
    $outerClock = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath $app.Path -ArgumentList $arguments -PassThru
    $tree = $null
    try {
        $firstFrame = $null
        while ($outerClock.Elapsed.TotalSeconds -lt 50) {
            if ($process.HasExited) { throw "$($app.Label) exited before signalling a rendered frame." }
            if (Test-Path -LiteralPath $ready -PathType Leaf) {
                $value = [IO.File]::ReadAllText($ready)
                if ($value) {
                    $firstFrame = Read-Number $value
                    break
                }
            }
            Start-Sleep -Milliseconds 5
        }
        if ($null -eq $firstFrame) { throw "$($app.Label) did not signal a rendered frame." }
        $outerMs = $outerClock.Elapsed.TotalMilliseconds
        Start-Sleep -Milliseconds 1300
        $tree = Get-ProcessTree $process.Id
        $memory = Get-PrivateWorkingSet $tree
        $cpuBefore = Get-CpuMilliseconds $tree
        $cpuClock = [Diagnostics.Stopwatch]::StartNew()
        Start-Sleep -Milliseconds 2000
        $cpuAfter = Get-CpuMilliseconds $tree
        $idleCpu = [Math]::Max(0, 100 * ($cpuAfter - $cpuBefore) / $cpuClock.Elapsed.TotalMilliseconds)
        $search = if ($searchEnabled) { Invoke-Search $query $metrics }
        return [pscustomobject]@{
            app = $app.Label
            count = $count
            attempt = $attempt
            firstRenderedFrameMs = [Math]::Round($firstFrame, 2)
            launchToMarkerMs = [Math]::Round($outerMs, 2)
            privateWorkingSetMiB = [Math]::Round($memory / 1MB, 2)
            idleCpuPercentOfOneCore = [Math]::Round($idleCpu, 2)
            processCount = $tree.Count
            search = $search
        }
    } finally {
        if ($null -eq $tree -and -not $process.HasExited) {
            $tree = Get-ProcessTree $process.Id
        }
        $children = @(
            foreach ($id in $tree) {
                if ($id -eq $process.Id) { continue }
                try {
                    $child = Get-Process -Id $id -ErrorAction Stop
                    [void]$child.Handle
                    if ($child.StartTime -ge $process.StartTime) { $child }
                } catch { }
            }
        )
        if (-not $process.HasExited) {
            [void]$process.CloseMainWindow()
            if (-not $process.WaitForExit(3500)) {
                $process.Kill()
                [void]$process.WaitForExit(2000)
            }
        }
        $drain = [Diagnostics.Stopwatch]::StartNew()
        foreach ($child in $children) {
            try {
                $remainingMs = [Math]::Max(0, 1500 - $drain.ElapsedMilliseconds)
                if (-not $child.HasExited -and -not $child.WaitForExit([int]$remainingMs)) {
                    $child.Kill()
                    [void]$child.WaitForExit(1500)
                }
            } catch { } finally { $child.Dispose() }
        }
        $process.Dispose()
    }
}

function Get-Median($values) {
    $sorted = @($values | Sort-Object)
    if (-not $sorted.Count) { return $null }
    $half = [int][Math]::Floor($sorted.Count / 2)
    if (($sorted.Count % 2) -eq 1) { return $sorted[$half] }
    return [Math]::Round(($sorted[$half - 1] + $sorted[$half]) / 2, 2)
}

$trials = @(
    foreach ($count in $Counts) {
        foreach ($app in $apps) {
            Write-Host "Warm-up $($app.Label), $count accounts"
            [void](Invoke-Trial $app $count 0 $false)
        }
        foreach ($attempt in 1..$Runs) {
            $order = @($apps)
            if ($attempt % 2 -eq 0) { [Array]::Reverse($order) }
            foreach ($app in $order) {
                Write-Host "Benchmark $($app.Label), $count accounts, run $attempt/$Runs"
                Invoke-Trial $app $count $attempt $MeasureSearch.IsPresent
            }
        }
    }
)
$summary = @(
    foreach ($group in ($trials | Group-Object app, count)) {
        $sample = $group.Group[0]
        $search = @($group.Group | Where-Object { $_.search -and -not $_.search.error })
        [pscustomobject]@{
            app = $sample.app
            count = $sample.count
            runs = $group.Count
            firstRenderedFrameMs = Get-Median $group.Group.firstRenderedFrameMs
            launchToMarkerMs = Get-Median $group.Group.launchToMarkerMs
            privateWorkingSetMiB = Get-Median $group.Group.privateWorkingSetMiB
            idleCpuPercentOfOneCore = Get-Median $group.Group.idleCpuPercentOfOneCore
            searchMs = Get-Median @($search | ForEach-Object { $_.search.latencyMs })
            validSearchRuns = $search.Count
        }
    }
)
[pscustomobject]@{
    measuredAt = [DateTimeOffset]::Now
    requestedWindowDip = '1180 x 770'
    machine = [ordered]@{
        windows = Get-CimInstance Win32_OperatingSystem | Select-Object Caption, BuildNumber
        cpu = Get-CimInstance Win32_Processor | Select-Object Name, NumberOfCores, NumberOfLogicalProcessors
        installedGraphics = @(Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name)
        physicalMemoryGiB = [Math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB, 2)
    }
    warmupPerAppAndCount = 1
    searchQuery = if ($MeasureSearch) { 'account0001' } else { $null }
    searchTiming = if ($MeasureSearch) { 'Fixture input update to rendered frame; no OS keyboard dispatch' } else { $null }
    executables = @($apps | ForEach-Object {
        [pscustomobject]@{ app = $_.Label; path = $_.Path; bytes = (Get-Item -LiteralPath $_.Path).Length }
    })
    summary = $summary
    trials = $trials
} | ConvertTo-Json -Depth 7 | Set-Content -Encoding UTF8 -LiteralPath $outputPath

$summary | Format-Table -AutoSize
Write-Host "Raw results: $outputPath"

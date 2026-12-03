[CmdletBinding()]
param(
    [switch]$UseReleaseInstaller,
    [string]$MakeNsis
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$artifacts = Join-Path $root 'artifacts\win-x64'
$stage = Join-Path $root '.output\gpui-windows-package'
$setup = Join-Path $artifacts 'MultiChrome-win-x64-setup.exe'
$portable = Join-Path $artifacts 'MultiChrome-win-x64-portable.zip'
$binary = Join-Path $stage 'MultiChrome.exe'
$version = (Get-Item -LiteralPath $setup).VersionInfo.ProductVersion
$expectedHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $binary).Hash

Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [System.IO.Compression.ZipFile]::OpenRead($portable)
try {
    $entryNames = @($zip.Entries.FullName | Sort-Object)
    if (($entryNames -join '|') -cne 'LICENSE|MultiChrome.exe|third-party-rust.html') {
        throw 'The portable archive must contain the executable and notices at the root.'
    }
    $stream = $zip.GetEntry('MultiChrome.exe').Open()
    try {
        if ((Get-FileHash -Algorithm SHA256 -InputStream $stream).Hash -ne $expectedHash) {
            throw 'The portable executable differs from the staged GPUI binary.'
        }
    } finally {
        $stream.Dispose()
    }
} finally {
    $zip.Dispose()
}

$runId = [guid]::NewGuid().ToString('N')
$smoke = Join-Path $root ".output\package-smoke-$runId"
$install = Join-Path $smoke 'install with spaces'
$product = 'MultiChrome'
$mutexName = 'local.chromedesk.desktop-sim'
New-Item -ItemType Directory -Path $smoke | Out-Null
if (-not $UseReleaseInstaller) {
    $product = "MultiChrome installer test $runId"
    $mutexName = "local.chromedesk.installer-test-$runId"
    $setup = Join-Path $smoke 'MultiChrome-smoke-installer.exe'
    if (-not $MakeNsis) {
        $MakeNsis = Join-Path $stage 'nsis-3.13\Bin\makensis.exe'
    }
    $icon = Join-Path $root 'src-tauri\icons\icon.ico'
    & $MakeNsis /V2 /WX /INPUTCHARSET UTF8 "/DVERSION=$version" "/DPRODUCT_ID=$product" "/DAPP_MUTEX=$mutexName" "/DAPP_ICON=$icon" "/DPAYLOAD_DIR=$stage" "/DOUTPUT_FILE=$setup" (Join-Path $PSScriptRoot 'gpui-installer.nsi')
    if ($LASTEXITCODE -ne 0) { throw 'Failed to compile the isolated installer.' }
}

$registration = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$product"
if (Test-Path -LiteralPath $registration) {
    throw "Installer verification requires a fresh product registration: $registration"
}
$main = Join-Path $install 'MultiChrome.exe'
$uninstall = Join-Path $install 'uninstall.exe'
$retained = Join-Path $install 'existing-user-file.txt'

try {
    $mutex = [System.Threading.Mutex]::new($false, $mutexName)
    try {
        $setupProcess = Start-Process -FilePath $setup -ArgumentList "/S /D=$install" -WindowStyle Hidden -PassThru -Wait
        if ($setupProcess.ExitCode -ne 1 -or (Test-Path -LiteralPath $main)) {
            throw 'The installer must stop while MultiChrome is running.'
        }
    } finally {
        $mutex.Dispose()
    }

    $setupProcess = Start-Process -FilePath $setup -ArgumentList "/S /D=$install" -WindowStyle Hidden -PassThru -Wait
    if ($setupProcess.ExitCode -ne 0 -or (Get-FileHash -Algorithm SHA256 -LiteralPath $main).Hash -ne $expectedHash) {
        throw 'Silent installation failed.'
    }

    Set-Content -LiteralPath $retained -Value 'existing file' -Encoding ASCII
    Set-Content -LiteralPath $main -Value 'old executable' -Encoding ASCII
    Set-ItemProperty -LiteralPath $registration -Name DisplayVersion -Value '0.0.0'
    # Tauri's installer wrote the installation directory with surrounding quotes.
    Set-ItemProperty -LiteralPath $registration -Name InstallLocation -Value ('"{0}"' -f $install)

    $setupProcess = Start-Process -FilePath $setup -ArgumentList '/S' -WindowStyle Hidden -PassThru -Wait
    if ($setupProcess.ExitCode -ne 0 -or (Get-FileHash -Algorithm SHA256 -LiteralPath $main).Hash -ne $expectedHash) {
        throw 'Silent upgrade did not replace the old executable in its existing directory.'
    }
    $installed = Get-ItemProperty -LiteralPath $registration
    if ($installed.DisplayVersion -ne $version -or $installed.InstallLocation -ne $install) {
        throw 'The updated installer registration is incorrect.'
    }
    if ((Get-Content -LiteralPath $retained) -ne 'existing file') {
        throw 'The update changed an existing user file.'
    }
} finally {
    if (Test-Path -LiteralPath $uninstall -PathType Leaf) {
        $uninstallProcess = Start-Process -FilePath $uninstall -ArgumentList "/S _?=$install" -WindowStyle Hidden -PassThru -Wait
        if ($uninstallProcess.ExitCode -ne 0) { throw 'Silent uninstallation failed.' }
    }
}
if ((Test-Path -LiteralPath $registration) -or (Test-Path -LiteralPath $main) -or
    (Get-Content -LiteralPath $retained) -ne 'existing file') {
    throw 'Uninstallation must remove the app and leave existing user files in place.'
}
Write-Output "Verified GPUI $version portable, silent install, upgrade, and uninstall."

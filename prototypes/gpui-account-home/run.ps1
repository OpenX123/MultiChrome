[CmdletBinding()]
param(
    [ValidateRange(0, 100000)][int]$Fixture,
    [switch]$BuildOnly
)

$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$manifest = Join-Path $PSScriptRoot 'Cargo.toml'
$previousTargetDir = $env:CARGO_TARGET_DIR
$env:CARGO_TARGET_DIR = Join-Path $projectRoot '.output/gpui-account-home-target'

try {
    $appArgs = @()
    if ($PSBoundParameters.ContainsKey('Fixture')) {
        $appArgs = @('--fixture', $Fixture)
    }

    if ($BuildOnly) {
        cargo +1.100.1 build --locked --release --manifest-path $manifest
    } else {
        cargo +1.100.1 run --locked --release --manifest-path $manifest -- @appArgs
    }
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }
} finally {
    $env:CARGO_TARGET_DIR = $previousTargetDir
}

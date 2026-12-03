[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root 'src-gpui/Cargo.toml'
$target = Join-Path $root '.output/gpui-account-home-target'
$saved = $env:CARGO_TARGET_DIR
$env:CARGO_TARGET_DIR = $target

try {
    cargo +1.100.1-x86_64-pc-windows-msvc build --locked --release --manifest-path $manifest
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    $exe = Join-Path $target 'release/MultiChrome.exe'
    $output = Join-Path $root '.output/MultiChrome-GPUI.exe'
    Copy-Item -LiteralPath $exe -Destination $output -Force
    Get-Item -LiteralPath $output
} finally {
    $env:CARGO_TARGET_DIR = $saved
}

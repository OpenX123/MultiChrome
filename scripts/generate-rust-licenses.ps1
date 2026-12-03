param([string]$CargoAbout = 'cargo-about')

$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent $PSScriptRoot
$tauri = Join-Path $project 'src-tauri'
$manifest = Join-Path $tauri 'Cargo.toml'
$template = Join-Path $tauri 'about.hbs'
$outputDir = Join-Path $tauri 'gen/licenses'
$output = Join-Path $outputDir 'third-party-rust.html'
$temporary = Join-Path $outputDir ('third-party-rust-{0}.html' -f [guid]::NewGuid())

New-Item -ItemType Directory -Path $outputDir -Force | Out-Null
try {
    & $CargoAbout generate --manifest-path $manifest --locked --features custom-protocol --fail --output-file $temporary $template
    if ($LASTEXITCODE -ne 0) {
        throw "cargo-about returned exit code $LASTEXITCODE."
    }
    Move-Item -LiteralPath $temporary -Destination $output -Force
    Write-Output $output
} finally {
    if (Test-Path -LiteralPath $temporary) {
        Remove-Item -LiteralPath $temporary
    }
}

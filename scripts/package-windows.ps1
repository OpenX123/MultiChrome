$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$config = Get-Content -Raw -LiteralPath (Join-Path $root 'src-tauri\tauri.conf.json') | ConvertFrom-Json
$product = $config.productName
$version = $config.version
$build = Join-Path $root 'src-tauri\target\x86_64-pc-windows-msvc\release'
$binary = Join-Path $build "$product.exe"
$installer = Join-Path $build "bundle\nsis\${product}_${version}_x64-setup.exe"
if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) {
    throw "$binary was not found. Run the x64 Tauri release build first."
}
if (-not (Test-Path -LiteralPath $installer -PathType Leaf)) {
    throw "$installer was not found. Run the x64 Tauri release build with the NSIS bundle."
}
$artifacts = Join-Path $root 'artifacts\win-x64'
New-Item -ItemType Directory -Path $artifacts -Force | Out-Null
$portable = Join-Path $artifacts "$product-win-x64-portable.zip"
$setup = Join-Path $artifacts "$product-win-x64-offline-setup.exe"
$files = @(
    $binary
    (Join-Path $root 'README.md')
    (Join-Path $root 'TESTING.md')
    (Join-Path $root 'LICENSE')
    (Join-Path $root 'dist\third-party-frontend.md')
    (Join-Path $root 'src-tauri\gen\licenses\third-party-rust.html')
)
Compress-Archive -LiteralPath $files -DestinationPath $portable -Force
Copy-Item -LiteralPath $installer -Destination $setup -Force

$checksums = Get-FileHash -Algorithm SHA256 -LiteralPath $portable, $setup | ForEach-Object {
    '{0}  {1}' -f $_.Hash.ToLowerInvariant(), (Split-Path -Leaf $_.Path)
}
[System.IO.File]::WriteAllText((Join-Path $artifacts 'SHA256SUMS.txt'), ($checksums -join "`n") + "`n")
$checksums

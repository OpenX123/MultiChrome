[CmdletBinding()]
param(
    [string]$Binary,
    [string]$CargoAbout,
    [string]$MakeNsis
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root 'src-gpui\Cargo.toml'
$template = Join-Path $root 'src-gpui\about.hbs'
$stage = Join-Path $root '.output\gpui-windows-package'
$artifacts = Join-Path $root 'artifacts\win-x64'

function Get-VerifiedArchive {
    param([string]$Url, [string]$Path, [string]$Sha256)

    curl.exe --silent --show-error --fail --location --retry 3 --output $Path $Url
    if ($LASTEXITCODE -ne 0) { throw "Download failed: $Url" }
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash -ne $Sha256) {
        throw "Download failed SHA-256 verification: $Url"
    }
}

if (-not $Binary) {
    $Binary = Join-Path $root '.output\MultiChrome-GPUI.exe'
}
if (-not (Test-Path -LiteralPath $Binary -PathType Leaf)) {
    throw 'The GPUI executable is missing. Run scripts/build-gpui-windows.ps1 first.'
}

$cargoJson = cargo +1.100.1-x86_64-pc-windows-msvc metadata --manifest-path $manifest --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) { throw 'Failed to read the GPUI package metadata.' }
$packages = ($cargoJson | ConvertFrom-Json).packages
$version = ($packages | Where-Object name -ceq 'multichrome-gpui').version
if ($version -cnotmatch '^[0-9]+\.[0-9]+\.[0-9]+$') {
    throw "Expected a stable GPUI version, got $version."
}
if ((Get-Item -LiteralPath $Binary).VersionInfo.ProductVersion -cne $version) {
    throw "The GPUI executable version must match the manifest version $version. Rebuild it before packaging."
}

New-Item -ItemType Directory -Path $stage, $artifacts -Force | Out-Null
if (-not $CargoAbout) {
    $tool = 'cargo-about-0.9.3-x86_64-pc-windows-msvc'
    $CargoAbout = Join-Path $stage "$tool\cargo-about.exe"
    if (-not (Test-Path -LiteralPath $CargoAbout -PathType Leaf)) {
        $archive = Join-Path $stage "$tool.tar.gz"
        Get-VerifiedArchive -Path $archive `
            -Url "https://github.com/EmbarkStudios/cargo-about/releases/download/0.9.3/$tool.tar.gz" `
            -Sha256 '9e2942533ef1c592c4a70bdb384cae1550a3f5fc9ae40379b6662e3d2f16fe02'
        tar.exe -xzf $archive -C $stage
        if ($LASTEXITCODE -ne 0) { throw 'Failed to extract cargo-about.' }
    }
}
if (-not $MakeNsis) {
    $nsis = Join-Path $stage 'nsis-3.13'
    $MakeNsis = Join-Path $nsis 'Bin\makensis.exe'
    if (-not (Test-Path -LiteralPath $MakeNsis -PathType Leaf)) {
        $archive = Join-Path $stage 'nsis-3.13.zip'
        Get-VerifiedArchive -Path $archive `
            -Url 'https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip' `
            -Sha256 'ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8'
        Expand-Archive -LiteralPath $archive -DestinationPath $stage -Force
    }
}

$license = Join-Path $stage 'LICENSE'
$notices = Join-Path $stage 'third-party-rust.html'
$executable = Join-Path $stage 'MultiChrome.exe'
Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination $license -Force
Copy-Item -LiteralPath $Binary -Destination $executable -Force

$savedToolchain = $env:RUSTUP_TOOLCHAIN
$env:RUSTUP_TOOLCHAIN = '1.100.1-x86_64-pc-windows-msvc'
try {
    & $CargoAbout generate --manifest-path $manifest --locked --fail --output-file $notices $template
    if ($LASTEXITCODE -ne 0) { throw "License generation failed with exit code $LASTEXITCODE." }
} finally {
    $env:RUSTUP_TOOLCHAIN = $savedToolchain
}

# The asset crate's Cargo license describes its Rust code. The embedded icons
# carry a separate ISC and MIT notice in the published crate.
$assetManifest = ($packages | Where-Object name -ceq 'gpui-kit-assets').manifest_path
$iconLicense = Join-Path (Split-Path -Parent $assetManifest) 'LICENSE-LUCIDE'
$iconText = [System.Net.WebUtility]::HtmlEncode([System.IO.File]::ReadAllText($iconLicense))
$noticeSection = "<section><h2>GPUI Kit icons</h2><pre>$iconText</pre></section>"
$noticesText = [System.IO.File]::ReadAllText($notices).Replace('<!-- Bundled icon notice -->', $noticeSection)
[System.IO.File]::WriteAllText($notices, $noticesText)

$setup = Join-Path $artifacts 'MultiChrome-win-x64-setup.exe'
$portable = Join-Path $artifacts 'MultiChrome-win-x64-portable.zip'
$icon = Join-Path $root 'src-tauri\icons\icon.ico'
& $MakeNsis /V2 /WX /INPUTCHARSET UTF8 "/DVERSION=$version" "/DAPP_ICON=$icon" "/DPAYLOAD_DIR=$stage" "/DOUTPUT_FILE=$setup" (Join-Path $PSScriptRoot 'gpui-installer.nsi')
if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $setup -PathType Leaf)) {
    throw 'Failed to build the GPUI installer.'
}

Compress-Archive -LiteralPath $executable, $license, $notices -DestinationPath $portable -Force
$checksums = Get-FileHash -Algorithm SHA256 -LiteralPath $setup, $portable | ForEach-Object {
    '{0}  {1}' -f $_.Hash.ToLowerInvariant(), (Split-Path -Leaf $_.Path)
}
[System.IO.File]::WriteAllText((Join-Path $artifacts 'SHA256SUMS.txt'), ($checksums -join "`n") + "`n")
$checksums

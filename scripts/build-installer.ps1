<#
.SYNOPSIS
    Build the release programs and the Windows installer (dist\TelemetryLogger-<version>-setup.exe).

.DESCRIPTION
    Needs Inno Setup 6 (https://jrsoftware.org/isinfo.php, or
    "winget install JRSoftware.InnoSetup"). ISCC.exe is looked up in
    $env:ISCC, on PATH and in the usual install folders.

.PARAMETER SkipBuild
    Package the programs already in target\release without running cargo.
#>
param([switch]$SkipBuild)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# Version from [workspace.package] in Cargo.toml.
$cargo = Get-Content (Join-Path $root 'Cargo.toml') -Raw
if ($cargo -notmatch '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') {
    throw 'version not found in [workspace.package] of Cargo.toml'
}
$version = $Matches[1]

function Find-Iscc {
    if ($env:ISCC -and (Test-Path $env:ISCC)) { return $env:ISCC }
    $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    foreach ($dir in @(
            "$env:LOCALAPPDATA\Programs\Inno Setup 6",
            "${env:ProgramFiles(x86)}\Inno Setup 6",
            "$env:ProgramFiles\Inno Setup 6")) {
        $p = Join-Path $dir 'ISCC.exe'
        if (Test-Path $p) { return $p }
    }
    throw 'Inno Setup 6 not found: install it (winget install JRSoftware.InnoSetup) or set $env:ISCC'
}
$iscc = Find-Iscc

if (-not $SkipBuild) {
    Write-Host "Building release $version..."
    cargo build --release --locked -p tl-logger -p tl-viewer -p tl-overlay
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
}
foreach ($exe in 'tl-logger.exe', 'tl-logger-cli.exe', 'tl-viewer.exe', 'tl-overlay.exe') {
    if (-not (Test-Path (Join-Path $root "target\release\$exe"))) { throw "target\release\$exe missing" }
}

Write-Host "Packaging with $iscc..."
& $iscc /Q "/DAppVersion=$version" "/DBinDir=$root\target\release" (Join-Path $root 'installer\telemetry_logger.iss')
if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }

$out = Join-Path $root "dist\TelemetryLogger-$version-setup.exe"
Write-Host ("Installer: {0} ({1:N1} MB)" -f $out, ((Get-Item $out).Length / 1MB))

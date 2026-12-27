<#
.SYNOPSIS
  Build and package the official Windows Portable ZIP release (debug-capture strictly excluded)
  and generate a verified SHA-256 checksum file.
.EXAMPLE
  pwsh -File .\scripts\package-portable.ps1 -Version 0.1.0 -Jobs 2
#>
param(
    [string]$Version = "0.1.0",
    [int]$Jobs = 0,
    [switch]$SkipBuild,
    [switch]$SkipSiteSync
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $RepoRoot

if (-not $SkipBuild) {
    Write-Host "[1/4] Building frontend production bundle..."
    npm run build
    if ($LASTEXITCODE -ne 0) { throw "Frontend build failed" }

    Write-Host "[2/4] Building release binary (custom-protocol ONLY; debug-capture excluded)..."
    $env:CARGO_INCREMENTAL = "0"
    $cargoArgs = @("build", "--release", "-p", "allaganeye-stats", "--features", "custom-protocol")
    if ($Jobs -gt 0) {
        $cargoArgs += @("-j", "$Jobs")
    }
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw "Cargo release build failed" }
}

$ExePath = Join-Path $RepoRoot "target\release\allaganeye-stats.exe"
if (-not (Test-Path $ExePath)) {
    throw "Release executable not found at $ExePath"
}

Write-Host "[3/4] Assembling Portable ZIP staging folder..."
$OutDir = Join-Path $RepoRoot "dist-release"
$StageName = "allaganeye-stats-v$Version-win64-portable"
$StageDir = Join-Path $OutDir $StageName
$ZipPath = Join-Path $OutDir "$StageName.zip"
$ShaPath = "$ZipPath.sha256"

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

Copy-Item $ExePath (Join-Path $StageDir "allaganeye-stats.exe")
Copy-Item (Join-Path $RepoRoot "LICENSE") (Join-Path $StageDir "LICENSE")
Copy-Item (Join-Path $RepoRoot "packaging\README.txt") (Join-Path $StageDir "README.txt")

# Audit: ensure zero config/auth/data/debug_captures artifacts leaked into staging
foreach ($forbidden in @("config", "data", "debug_captures", "screenshots")) {
    if (Test-Path (Join-Path $StageDir $forbidden)) {
        throw "Forbidden runtime folder leaked into portable package: $forbidden"
    }
}

Write-Host "[4/4] Creating Portable ZIP and SHA-256 checksum..."
Compress-Archive -Path "$StageDir\*" -DestinationPath $ZipPath -CompressionLevel Optimal
$Hash = (Get-FileHash -Path $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
"$Hash  $StageName.zip" | Out-File -FilePath $ShaPath -Encoding ascii -NoNewline
$Size = (Get-Item $ZipPath).Length

if (-not $SkipSiteSync) {
    Write-Host "[5/5] Syncing release metadata and SHA-256 command into site/..."
    & (Join-Path $PSScriptRoot "sync-site-release.ps1") `
        -Version $Version `
        -FileName "$StageName.zip" `
        -Sha256 $Hash `
        -SizeBytes $Size
}

Write-Host ""
Write-Host "Portable ZIP ready:"
Write-Host "  File      : $ZipPath"
Write-Host "  Size      : $Size bytes"
Write-Host "  SHA256    : $Hash"
Write-Host "  HashFile  : $ShaPath"
Write-Host "  DeployUrl : https://log.allaganeye.cc/downloads/$StageName.zip"

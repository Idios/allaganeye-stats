<#
.SYNOPSIS
  Synchronize release metadata (version, same-domain download URL, file size, SHA-256,
  and the 1-command PowerShell hash verification snippet) into site/releases.json,
  site/index.html, and site/changelog/index.html.
.EXAMPLE
  powershell -File .\scripts\sync-site-release.ps1 -Version 0.1.0 -FileName allaganeye-stats-v0.1.0-win64-portable.zip -Sha256 <64-hex> -SizeBytes 5683200
#>
param(
    [Parameter(Mandatory = $true)]
    [string]$Version,

    [Parameter(Mandatory = $true)]
    [string]$FileName,

    [Parameter(Mandatory = $true)]
    [ValidatePattern('^[0-9a-fA-F]{64}$')]
    [string]$Sha256,

    [Parameter(Mandatory = $true)]
    [long]$SizeBytes,

    [string]$PublishedAt = (Get-Date -Format "yyyy-MM-dd"),
    [string]$BaseDownloadUrl = "https://log.allaganeye.cc/downloads",
    [string]$SiteDir = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($SiteDir)) {
    $SiteDir = Join-Path $RepoRoot "site"
}

$Utf8NoBom = [System.Text.UTF8Encoding]::new($false)
$ShaLower = $Sha256.ToLowerInvariant()
$DownloadUrl = "$($BaseDownloadUrl.TrimEnd('/'))/$FileName"
$MirrorUrl = "https://github.com/Idios/allaganeye-stats/releases/tag/v$Version"
$SizeMb = [Math]::Round($SizeBytes / 1MB, 2)
$SizeText = ("{0:N2} MB（{1:N0} bytes）" -f $SizeMb, $SizeBytes)

function Replace-Strict {
    param(
        [string]$Text,
        [string]$Pattern,
        [string]$Replacement,
        [string]$Label
    )
    $rx = [regex]::new($Pattern, [System.Text.RegularExpressions.RegexOptions]::Singleline)
    if (-not $rx.IsMatch($Text)) {
        throw "Failed to locate marker '$Label' while syncing site files."
    }
    return $rx.Replace($Text, [System.Text.RegularExpressions.MatchEvaluator]{ param($m) $Replacement }, 1)
}

# 1. Update site/releases.json
$ReleasesPath = Join-Path $SiteDir "releases.json"
$ReleasesJson = [System.IO.File]::ReadAllText($ReleasesPath, $Utf8NoBom) | ConvertFrom-Json
$ReleasesJson.latest = $Version

$existing = $null
foreach ($rel in $ReleasesJson.releases) {
    if ($rel.version -eq $Version) {
        $existing = $rel
        break
    }
}

if ($null -ne $existing) {
    $existing.status = "released"
    $existing.publishedAt = $PublishedAt
    $existing.fileName = $FileName
    $existing.downloadUrl = $DownloadUrl
    if ($existing.PSObject.Properties.Name -contains "mirrorUrl") {
        $existing.mirrorUrl = $MirrorUrl
    } else {
        $existing | Add-Member -NotePropertyName "mirrorUrl" -NotePropertyValue $MirrorUrl
    }
    $existing.sha256 = $ShaLower
    $existing.sizeBytes = $SizeBytes
} else {
    $entry = [ordered]@{
        version          = $Version
        status           = "released"
        publishedAt      = $PublishedAt
        fileName         = $FileName
        downloadUrl      = $DownloadUrl
        mirrorUrl        = $MirrorUrl
        sha256           = $ShaLower
        sizeBytes        = $SizeBytes
        os               = "Windows 10 / 11 (64-bit, 非昇格)"
        supportedPatches = "FF14 Patch 7.x"
    }
    $ReleasesJson.releases = @($entry) + @($ReleasesJson.releases)
}

$JsonOut = ($ReleasesJson | ConvertTo-Json -Depth 6) + "`n"
[System.IO.File]::WriteAllText($ReleasesPath, $JsonOut, $Utf8NoBom)

# 2. Update site/index.html (download button, metadata table, and 1-command SHA-256 check)
$IndexPath = Join-Path $SiteDir "index.html"
$IndexHtml = [System.IO.File]::ReadAllText($IndexPath, $Utf8NoBom)

$IndexHtml = Replace-Strict $IndexHtml `
    '<a class="btn btn-primary" id="download-btn"[^>]*>.*?</a>' `
    "<a class=`"btn btn-primary`" id=`"download-btn`" href=`"$DownloadUrl`" download>ダウンロード (v$Version)</a>" `
    "index.html#download-btn"

$IndexHtml = Replace-Strict $IndexHtml `
    '<td id="release-version">.*?</td>' `
    "<td id=`"release-version`"><code>v$Version</code>（$PublishedAt 公開）</td>" `
    "index.html#release-version"

$IndexHtml = Replace-Strict $IndexHtml `
    '<td id="release-filename">.*?</td>' `
    "<td id=`"release-filename`"><code>$FileName</code></td>" `
    "index.html#release-filename"

$IndexHtml = Replace-Strict $IndexHtml `
    '<td id="release-size">.*?</td>' `
    "<td id=`"release-size`">$SizeText</td>" `
    "index.html#release-size"

$IndexHtml = Replace-Strict $IndexHtml `
    '<a id="mirror-link"[^>]*>.*?</a>' `
    "<a id=`"mirror-link`" href=`"$MirrorUrl`" target=`"_blank`" rel=`"noopener`">GitHub Releases</a>" `
    "index.html#mirror-link"

$IndexHtml = Replace-Strict $IndexHtml `
    '<code id="sha256-val">.*?</code>' `
    "<code id=`"sha256-val`">$ShaLower</code>" `
    "index.html#sha256-val"

$PsVerifyCmd = "if ((Get-FileHash .\$FileName -Algorithm SHA256).Hash -eq '$ShaLower') { 'OK (一致)' } else { 'NG (不一致)' }"
$IndexHtml = Replace-Strict $IndexHtml `
    '<code id="sha256-cmd">.*?</code>' `
    "<code id=`"sha256-cmd`">$PsVerifyCmd</code>" `
    "index.html#sha256-cmd"

[System.IO.File]::WriteAllText($IndexPath, $IndexHtml, $Utf8NoBom)

# 3. Update site/changelog/index.html
$ChangelogPath = Join-Path $SiteDir "changelog\index.html"
$ChangelogHtml = [System.IO.File]::ReadAllText($ChangelogPath, $Utf8NoBom)
$ChangelogHtml = Replace-Strict $ChangelogHtml `
    '<code id="changelog-latest-sha256">.*?</code>' `
    "<code id=`"changelog-latest-sha256`">$ShaLower</code>" `
    "changelog/index.html#changelog-latest-sha256"

[System.IO.File]::WriteAllText($ChangelogPath, $ChangelogHtml, $Utf8NoBom)

Write-Host "Site release metadata synced successfully:"
Write-Host "  Version     : v$Version ($PublishedAt)"
Write-Host "  DownloadUrl : $DownloadUrl"
Write-Host "  Size        : $SizeText"
Write-Host "  SHA-256     : $ShaLower"

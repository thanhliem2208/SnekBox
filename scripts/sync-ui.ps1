param(
  [string]$SourceUi = "",
  [string]$TargetUi = (Join-Path $PSScriptRoot "..\apps\desktop\ui")
)

$ErrorActionPreference = "Stop"

New-Item -ItemType Directory -Path $TargetUi -Force | Out-Null

if (-not [string]::IsNullOrWhiteSpace($SourceUi)) {
  if (-not (Test-Path $SourceUi)) {
    throw "Source UI directory not found: $SourceUi"
  }
  Get-ChildItem -Path $TargetUi -Force | Where-Object { $_.Name -ne "bridge" } | Remove-Item -Recurse -Force
  Copy-Item -Path (Join-Path $SourceUi "*") -Destination $TargetUi -Recurse -Force
}

$indexPath = Join-Path $TargetUi "index.html"
if (-not (Test-Path $indexPath)) {
  throw "Target index.html not found: $indexPath"
}
$html = [System.IO.File]::ReadAllText($indexPath, [System.Text.Encoding]::UTF8)

$html = $html.Replace(
  "<title class=`"document__title`">MyStack 1.0</title>",
  "<title class=`"document__title`">MyStack 2.0 (Rust + Tauri)</title>"
)
$html = $html.Replace(
  "<span class=`"brand__badge`">v1.0</span>",
  "<span class=`"brand__badge`">v2.0</span>"
)
$html = $html.Replace(
  "connect-src 'none';",
  "connect-src ipc: http://ipc.localhost https://ipc.localhost;"
)
$html = $html.Replace(
  "style-src 'self';",
  "style-src 'self' 'unsafe-inline';"
)

$mediaCssTag = "  <link class=`"document__style`" rel=`"stylesheet`" href=`"media.css`">"
$v2CssTag = "  <link class=`"document__style`" rel=`"stylesheet`" href=`"bridge/v2-storage-migration.css`">"
if (-not $html.Contains("bridge/v2-storage-migration.css") -and $html.Contains($mediaCssTag)) {
  $html = $html.Replace($mediaCssTag, $mediaCssTag + "`r`n" + $v2CssTag)
}

$bridgeTag = "  <script class=`"document__script`" src=`"bridge/tauri-api.js`"></script>`r`n"
$storeTag = "  <script class=`"document__script`" src=`"components/store.js`"></script>"
if (-not $html.Contains("bridge/tauri-api.js") -and $html.Contains($storeTag)) {
  $html = $html.Replace($storeTag, $bridgeTag + $storeTag)
}

$v2Tag = "  <script class=`"document__script`" src=`"bridge/v2-storage-migration.js`"></script>`r`n"
$appTag = "  <script class=`"document__script`" src=`"app.js`"></script>"
if (-not $html.Contains("bridge/v2-storage-migration.js") -and $html.Contains($appTag)) {
  $html = $html.Replace($appTag, $appTag + "`r`n" + $v2Tag)
}

$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($indexPath, $html, $utf8NoBom)

Write-Host "UI synced successfully to $TargetUi"

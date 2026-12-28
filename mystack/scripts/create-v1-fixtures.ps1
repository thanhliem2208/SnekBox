param(
  [string]$OutDir = (Join-Path $PSScriptRoot "..\tests\fixtures\.generated"),
  [switch]$Force
)

$ErrorActionPreference = "Stop"
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)

function Write-Utf8NoBom {
  param(
    [string]$Path,
    [string]$Content
  )
  $parent = Split-Path -Parent $Path
  if ($parent -and -not (Test-Path $parent)) {
    New-Item -ItemType Directory -Path $parent -Force | Out-Null
  }
  [System.IO.File]::WriteAllText($Path, $Content, $utf8NoBom)
}

function Remove-TreeSafeWithJunctions {
  param([string]$TargetPath)
  if (-not (Test-Path -LiteralPath $TargetPath)) { return }
  $stack = New-Object System.Collections.Generic.List[string]
  Get-ChildItem -LiteralPath $TargetPath -Force -Recurse -ErrorAction SilentlyContinue | ForEach-Object {
    if ($_.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
      $stack.Add($_.FullName)
    }
  }
  $stack | Sort-Object Length -Descending | ForEach-Object {
    if (Test-Path -LiteralPath $_) {
      cmd /c rmdir "$_" | Out-Null
    }
  }
  Remove-Item -LiteralPath $TargetPath -Recurse -Force
}

$resolvedOut = [System.IO.Path]::GetFullPath($OutDir)
if (Test-Path -LiteralPath $resolvedOut) {
  if (-not $Force) {
    throw "Output directory already exists. Pass -Force to recreate: $resolvedOut"
  }
  Remove-TreeSafeWithJunctions -TargetPath $resolvedOut
}

New-Item -ItemType Directory -Path $resolvedOut -Force | Out-Null

$minRoot = Join-Path $resolvedOut "v1-minimal"
Write-Utf8NoBom (Join-Path $minRoot "data\settings.json") (@{
  apachePort = 80
  apacheSslPort = 443
  mysqlPort = 3306
  phpRuntime = "php84"
  databaseServer = "mariadb"
  tld = "test"
} | ConvertTo-Json -Depth 4)
Write-Utf8NoBom (Join-Path $minRoot "data\sites.json") (@{
  demo = @{
    php = "php84"
    https = $false
    enabled = $true
  }
} | ConvertTo-Json -Depth 4)
Write-Utf8NoBom (Join-Path $minRoot "www\demo\index.php") "<?php echo 'demo';"

$fullRoot = Join-Path $resolvedOut "v1-full"
Write-Utf8NoBom (Join-Path $fullRoot "data\settings.json") (@{
  apachePort = 8080
  apacheSslPort = 8443
  mysqlPort = 3307
  phpRuntime = "php83"
  databaseServer = "mariadb"
  tld = "test"
  customKeep = "preserve-me"
} | ConvertTo-Json -Depth 4)
Write-Utf8NoBom (Join-Path $fullRoot "data\sites.json") (@{
  shop = @{
    php = "php83"
    https = $true
    enabled = $true
    dbName = "shop_db"
  }
  "nasani-site" = @{
    php = "php82"
    https = $false
    enabled = $true
    dbName = "nasani_db"
  }
} | ConvertTo-Json -Depth 4)
Write-Utf8NoBom (Join-Path $fullRoot "data\mariadb\.initialized") ""
Write-Utf8NoBom (Join-Path $fullRoot "data\mariadb\data\ibdata1") "mariadb-fixture-data"
Write-Utf8NoBom (Join-Path $fullRoot "data\activity.json") (@(
  @{
    id = "act_1"
    at = "2026-01-01T00:00:00Z"
    category = "service"
    action = "start"
    target = "apache"
    status = "ok"
    detail = ""
  }
) | ConvertTo-Json -Depth 4)
Write-Utf8NoBom (Join-Path $fullRoot "data\jobs.json") (@(
  @{
    id = "job_1"
    type = "deploy"
    label = "Deploy shop"
    project = "shop"
    status = "running"
  }
) | ConvertTo-Json -Depth 4)
Write-Utf8NoBom (Join-Path $fullRoot "data\db-history.json") (@(
  @{
    id = "dbh_1"
    at = "2026-01-01T00:00:00Z"
    action = "backup"
    target = "shop_db"
  }
) | ConvertTo-Json -Depth 4)
Write-Utf8NoBom (Join-Path $fullRoot "data\deploy-history.json") (@(
  @{
    id = "deph_1"
    at = "2026-01-01T00:00:00Z"
    host = "demo.example.com"
  }
) | ConvertTo-Json -Depth 4)
Write-Utf8NoBom (Join-Path $fullRoot "data\backup-schedule.json") (@{
  enabled = $false
  time = "02:00"
  projects = @("shop")
  retention = 7
  backupType = "full"
} | ConvertTo-Json -Depth 4)
Write-Utf8NoBom (Join-Path $fullRoot "data\deploy-profiles.json") (@(
  @{
    id = "dp_legacy_1"
    name = "Legacy Electron Profile"
    protocol = "ftp"
    host = "demo.example.com"
    port = 21
    user = "deploy"
    password = "enc:bGVnYWN5"
    remotePath = "/public_html"
    remoteDbHost = "localhost"
    remoteDbPort = 3306
    remoteDbName = "demo_db"
    remoteDbUser = "demo_u"
    remoteDbPass = "enc:ZGJwYXNz"
  }
) | ConvertTo-Json -Depth 4)
Write-Utf8NoBom (Join-Path $fullRoot "data\phpmyadmin\secret") "0123456789abcdef0123456789abcdef"
Write-Utf8NoBom (Join-Path $fullRoot "www\shop\index.php") "<?php echo 'shop';"
Write-Utf8NoBom (Join-Path $fullRoot "www\nasani-site\config\type-photo.php") "<?php return ['banner' => ['kind' => 'static'], 'gallery' => ['kind' => 'album']];"

$brokenRoot = Join-Path $resolvedOut "v1-broken"
Write-Utf8NoBom (Join-Path $brokenRoot "data\mysql\data\ibdata1") "unmarked-db-data"
Write-Utf8NoBom (Join-Path $brokenRoot "data\broken.json") "{ invalid json"
Write-Utf8NoBom (Join-Path $brokenRoot "data\settings.json") (@{
  apachePort = 80
  unknownField = "keep-unknown"
} | ConvertTo-Json -Depth 4)
Write-Utf8NoBom (Join-Path $brokenRoot "data\sites.json") (@{
  external = @{
    path = "Z:\MissingDrive\site"
    php = "php84"
    enabled = $true
  }
} | ConvertTo-Json -Depth 4)

$junctionRoot = Join-Path $resolvedOut "v1-junction"
Write-Utf8NoBom (Join-Path $junctionRoot "data\settings.json") (@{ apachePort = 80 } | ConvertTo-Json)
$protectedDir = Join-Path $junctionRoot "www\protected"
Write-Utf8NoBom (Join-Path $protectedDir "secret.txt") "must-never-be-deleted"
$tmpDir = Join-Path $junctionRoot "data\tmp"
New-Item -ItemType Directory -Path $tmpDir -Force | Out-Null
$junctionPath = Join-Path $tmpDir "link-to-www"
$junctionCreated = $false
try {
  New-Item -ItemType Junction -Path $junctionPath -Target $protectedDir -ErrorAction Stop | Out-Null
  $junctionCreated = $true
} catch {
  $junctionCreated = $false
}

$manifest = @{
  generatedAt = (Get-Date).ToUniversalTime().ToString("o")
  outDir = $resolvedOut
  fixtures = @(
    @{ name = "v1-minimal"; path = $minRoot },
    @{ name = "v1-full"; path = $fullRoot },
    @{ name = "v1-broken"; path = $brokenRoot },
    @{ name = "v1-junction"; path = $junctionRoot; junctionCreated = $junctionCreated }
  )
}
Write-Utf8NoBom (Join-Path $resolvedOut "manifest.json") ($manifest | ConvertTo-Json -Depth 5)

Write-Host "Fixtures generated at $resolvedOut (junctionCreated=$junctionCreated)"

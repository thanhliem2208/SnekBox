param(
  [string]$ProcessName = "snekbox-desktop",
  [int]$Samples = 60,
  [int]$IntervalSeconds = 1,
  [string]$OutputJson = ""
)

$ErrorActionPreference = "Stop"

function Get-TreePids([int[]]$RootPids) {
  $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name
  $selected = New-Object "System.Collections.Generic.HashSet[int]"
  foreach ($id in $RootPids) { [void]$selected.Add($id) }
  do {
    $before = $selected.Count
    foreach ($p in $all) {
      if ($selected.Contains([int]$p.ParentProcessId)) {
        [void]$selected.Add([int]$p.ProcessId)
      }
    }
  } while ($selected.Count -ne $before)
  return @($selected)
}

$serviceNames = @("httpd", "php-cgi", "mysqld", "mariadbd", "nginx", "redis-server", "mailpit")
$records = @()

for ($i = 1; $i -le $Samples; $i++) {
  $roots = @(Get-Process -Name $ProcessName -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id)
  if ($roots.Count -eq 0) {
    Write-Host "Sample $i/$Samples : process '$ProcessName' not running"
    Start-Sleep -Seconds $IntervalSeconds
    continue
  }
  $treePids = Get-TreePids $roots
  $appWsPrivate = 0
  $appPrivateBytes = 0
  $svcWsPrivate = 0

  foreach ($procId in $treePids) {
    $p = Get-Process -Id $procId -ErrorAction SilentlyContinue
    if (-not $p) { continue }
    $ws = (Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess = $procId" -ErrorAction SilentlyContinue).WorkingSetPrivate
    if (-not $ws) { $ws = $p.WorkingSet64 }
    $pb = $p.PrivateMemorySize64
    if ($serviceNames -contains $p.ProcessName.ToLower()) {
      $svcWsPrivate += [double]$ws
    } else {
      $appWsPrivate += [double]$ws
      $appPrivateBytes += [double]$pb
    }
  }

  $row = [PSCustomObject]@{
    Sample = $i
    Timestamp = (Get-Date).ToString("o")
    AppWsPrivateMiB = [Math]::Round($appWsPrivate / 1MB, 2)
    AppPrivateBytesMiB = [Math]::Round($appPrivateBytes / 1MB, 2)
    ServicesWsPrivateMiB = [Math]::Round($svcWsPrivate / 1MB, 2)
    TotalMiB = [Math]::Round(($appWsPrivate + $svcWsPrivate) / 1MB, 2)
    ProcessCount = $treePids.Count
  }
  $records += $row
  Write-Host ("[{0}/{1}] App WS-Private: {2} MiB | Private: {3} MiB | Services: {4} MiB | Procs: {5}" -f $i, $Samples, $row.AppWsPrivateMiB, $row.AppPrivateBytesMiB, $row.ServicesWsPrivateMiB, $row.ProcessCount)
  if ($i -lt $Samples) { Start-Sleep -Seconds $IntervalSeconds }
}

if ($records.Count -gt 0) {
  $sorted = $records | Sort-Object AppWsPrivateMiB
  $median = $sorted[[int][Math]::Floor($sorted.Count / 2)].AppWsPrivateMiB
  $peak = ($records | Measure-Object -Property AppWsPrivateMiB -Maximum).Maximum
  Write-Host ("Median App WS-Private: {0} MiB | Peak: {1} MiB" -f $median, $peak)
  if ($OutputJson) {
    $summary = [PSCustomObject]@{
      ProcessName = $ProcessName
      MedianAppWsPrivateMiB = $median
      PeakAppWsPrivateMiB = $peak
      Samples = $records
    }
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($OutputJson, ($summary | ConvertTo-Json -Depth 5), $utf8NoBom)
  }
}

param(
    [string]$ProcessName = 'snekbox-desktop',
    [int]$RootProcessId = 0,
    [string]$ExecutablePath,
    [ValidateRange(1, 86400)][int]$Samples = 60,
    [ValidateRange(1, 3600)][int]$IntervalSeconds = 1,
    [string]$CountersDirectory = '',
    [string]$OutputJson = ''
)

$ErrorActionPreference = 'Stop'

function Get-MetricSummary {
    param([object[]]$Values)
    $sorted = @($Values | Where-Object { $null -ne $_ } | Sort-Object)
    $count = $sorted.Count
    if (!$count) { return [pscustomobject]@{ ValidSamples = 0 } }

    $middle = [int][Math]::Floor($count / 2)
    $median = if ($count % 2) { $sorted[$middle] } else { ($sorted[$middle - 1] + $sorted[$middle]) / 2 }
    [pscustomobject]@{
        ValidSamples = $count
        Mean = [Math]::Round(($sorted | Measure-Object -Average).Average, 4)
        Median = [Math]::Round($median, 4)
        P95 = $sorted[[int][Math]::Ceiling($count * 0.95) - 1]
        Peak = $sorted[-1]
    }
}

function Get-Category {
    param($Entry, [int]$RootId)
    if ($Entry.ProcessId -eq $RootId) { return 'Rust' }
    switch -Regex ($Entry.Name) {
        '^msedgewebview2\.exe$' { return 'WebView2' }
        '^(httpd|php-cgi|mysqld|mariadbd|nginx|redis-server|mailpit|cloudflared)\.exe$' { return 'Services' }
        '^(cmd|powershell|pwsh|conhost|OpenConsole|WindowsTerminal)\.exe$' { return 'Terminal' }
        '^(git|php|node|netstat|openssl|mysqldump|mariadb-dump|mysql|mariadb|sftp|ssh|taskkill)\.exe$' { return 'Tools' }
        default { return 'Unknown' }
    }
}

function Get-MetricTotal {
    param([object[]]$Rows, [string]$Property)
    if (!$Rows.Count) { return 0.0 }
    $values = @($Rows | ForEach-Object { $_.$Property } | Where-Object { $null -ne $_ })
    if ($values.Count -ne $Rows.Count) { return $null }
    [Math]::Round(($values | Measure-Object -Sum).Sum, 4)
}

function Read-AppCounters {
    param([string]$Path, [int]$ProcessId, [long]$ProcessStartedMs)
    try {
        $share = [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete
        $stream = [IO.File]::Open($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, $share)
        try {
            $reader = [IO.StreamReader]::new($stream)
            $sample = $reader.ReadToEnd() | ConvertFrom-Json
        } finally {
            $stream.Dispose()
        }
        if ($sample.processId -eq $ProcessId -and $sample.metrics -and $sample.timestampMs -ge $ProcessStartedMs) { return $sample }
    } catch { }
}

function Get-AppCounterSummary {
    param($First, $Last, [long]$ProcessStartedMs)
    if (!$First -or !$Last -or $Last.timestampMs -le $First.timestampMs) { return $null }
    $minutes = ($Last.timestampMs - $First.timestampMs) / 60000.0
    $jobCpu = if ($null -ne $First.metrics.jobCpu100ns -and $null -ne $Last.metrics.jobCpu100ns) {
        ($Last.metrics.jobCpu100ns - $First.metrics.jobCpu100ns) / 10000.0
    }
    $calls = [ordered]@{}
    $totalCalls = 0
    foreach ($command in $Last.metrics.ipcCalls.PSObject.Properties) {
        $difference = [long]$command.Value - [long]$First.metrics.ipcCalls.PSObject.Properties[$command.Name].Value
        if ($difference -gt 0) {
            $calls[$command.Name] = $difference
            $totalCalls += $difference
        }
    }
    $views = @($Last.metrics.viewSamples | Where-Object { $_.sequence -gt $First.metrics.viewCount } | ForEach-Object { $_.milliseconds })
    $logBytes = $Last.metrics.logBytes - $First.metrics.logBytes
    $startup = if ($Last.metrics.startupReadyAtMs -ge $ProcessStartedMs) {
        $Last.metrics.startupReadyAtMs - $ProcessStartedMs
    }
    [ordered]@{
        ElapsedSeconds = [Math]::Round($minutes * 60, 3)
        IpcCalls = $calls
        IpcCallsPerMinute = [Math]::Round($totalCalls / $minutes, 4)
        LogBytes = $logBytes
        LogKiBPerMinute = [Math]::Round($logBytes / 1KB / $minutes, 4)
        SiteScans = $Last.metrics.siteScans - $First.metrics.siteScans
        DirectoryScans = $Last.metrics.directoryScans - $First.metrics.directoryScans
        JobProgressCalls = $Last.metrics.jobProgressCalls - $First.metrics.jobProgressCalls
        JobEvents = $Last.metrics.jobEvents - $First.metrics.jobEvents
        JobWrites = $Last.metrics.jobWrites - $First.metrics.jobWrites
        JobCpuMilliseconds = $jobCpu
        ViewCount = $Last.metrics.viewCount - $First.metrics.viewCount
        ViewReadyMilliseconds = Get-MetricSummary -Values $views
        StartupViewMilliseconds = $Last.metrics.startupViewMs
        ProcessStartupMilliseconds = $startup
    }
}

$rootCandidates = if ($RootProcessId) { Get-Process -Id $RootProcessId } else { Get-Process -Name $ProcessName }
if ($ExecutablePath) {
    $resolvedPath = (Resolve-Path -LiteralPath $ExecutablePath).Path
    $rootCandidates = @($rootCandidates | Where-Object { $_.Path -eq $resolvedPath })
}
$roots = @($rootCandidates)
if ($roots.Count -ne 1 -or !$roots[0].Path) {
    throw 'Chon dung mot tien trinh bang -RootProcessId va, neu can, -ExecutablePath.'
}
$root = $roots[0]
$rootStarted = $root.StartTime
$rootStartedMs = ([DateTimeOffset]$rootStarted).ToUnixTimeMilliseconds()
$counterPath = if ($CountersDirectory) { Join-Path $CountersDirectory "snekbox-counters-$($root.Id).json" }
$firstCounters = $null
$lastCounters = $null
$cpuCount = [Environment]::ProcessorCount
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$records = [System.Collections.Generic.List[object]]::new()
$previousCpu = @{}
$categories = @('Rust', 'WebView2', 'Services', 'Terminal', 'Tools', 'Unknown', 'App', 'Tree')

for ($i = 1; $i -le $Samples; $i++) {
    $sampleStarted = $clock.Elapsed.TotalSeconds
    $processes = @(Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId,Name,CreationDate)
    $children = @{}
    $rootEntry = $null
    foreach ($entry in $processes) {
        $parentId = [int]$entry.ParentProcessId
        if (!$children.ContainsKey($parentId)) { $children[$parentId] = [System.Collections.Generic.List[object]]::new() }
        $children[$parentId].Add($entry)
        if ($entry.ProcessId -eq $root.Id) { $rootEntry = $entry }
    }
    if (!$rootEntry) { break }
    $tree = [System.Collections.Generic.List[object]]::new()
    $visited = [System.Collections.Generic.HashSet[int]]::new()
    $tree.Add($rootEntry)
    [void]$visited.Add($root.Id)
    for ($j = 0; $j -lt $tree.Count; $j++) {
        $parent = $tree[$j]
        foreach ($entry in $children[[int]$parent.ProcessId]) {
            if ($entry.CreationDate -ge $parent.CreationDate -and $visited.Add([int]$entry.ProcessId)) {
                $tree.Add($entry)
            }
        }
    }

    $memory = @{}
    foreach ($counter in Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Property IDProcess,WorkingSetPrivate,PrivateBytes) {
        $memory[[int]$counter.IDProcess] = $counter
    }
    $liveProcesses = @{}
    foreach ($proc in Get-Process -Id @($tree | ForEach-Object { [int]$_.ProcessId }) -ErrorAction SilentlyContinue) {
        $liveProcesses[$proc.Id] = $proc
    }
    if ($liveProcesses[$root.Id].StartTime -ne $rootStarted) { break }
    $elapsed = $clock.Elapsed.TotalSeconds
    $cpuNow = @{}
    $rows = @(
        foreach ($entry in $tree) {
            $processId = [int]$entry.ProcessId
            $counter = $memory[$processId]
            $proc = $liveProcesses[$processId]
            $started = $proc.StartTime
            if ($started -and [Math]::Abs(($started - $entry.CreationDate).TotalMilliseconds) -ge 1) {
                $proc = $null
            }
            $key = "$processId/$($entry.CreationDate.Ticks)"
            $cpuPercent = $null
            if ($proc -and $null -ne $proc.CPU) {
                $seconds = $proc.CPU
                if ($previousCpu.ContainsKey($key) -and $elapsed -gt $previousCpu[$key].At) {
                    $prior = $previousCpu[$key]
                    $cpuPercent = [Math]::Max(0, ($seconds - $prior.Seconds) * 100 / (($elapsed - $prior.At) * $cpuCount))
                }
                $cpuNow[$key] = @{ At = $elapsed; Seconds = $seconds }
            }
            $workingSetPrivate = if ($proc -and $null -ne $counter.WorkingSetPrivate) { $counter.WorkingSetPrivate / 1MB }
            $privateBytes = if ($proc -and $null -ne $counter.PrivateBytes) { $counter.PrivateBytes / 1MB }
            [pscustomobject]@{
                ProcessId = $processId
                Name = $entry.Name
                Category = Get-Category $entry $root.Id
                WorkingSetPrivateMiB = $workingSetPrivate
                PrivateBytesMiB = $privateBytes
                CpuPercent = $cpuPercent
            }
        }
    )
    $previousCpu = $cpuNow
    $groups = [ordered]@{}
    foreach ($category in $categories) {
        $members = switch ($category) {
            'App' { $rows | Where-Object { $_.Category -in @('Rust', 'WebView2') } }
            'Tree' { $rows }
            default { $rows | Where-Object { $_.Category -eq $category } }
        }
        $groups[$category] = [pscustomobject]@{
            ProcessCount = @($members | Where-Object { $null -ne $_ }).Count
            WorkingSetPrivateMiB = Get-MetricTotal -Rows @($members | Where-Object { $null -ne $_ }) -Property WorkingSetPrivateMiB
            PrivateBytesMiB = Get-MetricTotal -Rows @($members | Where-Object { $null -ne $_ }) -Property PrivateBytesMiB
            CpuPercent = Get-MetricTotal -Rows @($members | Where-Object { $null -ne $_ }) -Property CpuPercent
        }
    }
    $records.Add([pscustomobject]@{
        Sample = $i
        Timestamp = (Get-Date).ToString('o')
        ElapsedSeconds = [Math]::Round($elapsed, 6)
        Groups = $groups
        Processes = $rows
    })
    if ($counterPath) {
        $counters = Read-AppCounters -Path $counterPath -ProcessId $root.Id -ProcessStartedMs $rootStartedMs
        if ($counters) {
            if (!$firstCounters) { $firstCounters = $counters }
            $lastCounters = $counters
        }
    }
    Write-Host ("[{0}/{1}] App WS-Private {2} MiB | Private Bytes {3} MiB | CPU {4}% | Process {5}" -f
        $i, $Samples, $groups.App.WorkingSetPrivateMiB, $groups.App.PrivateBytesMiB, $groups.App.CpuPercent, $rows.Count)
    $remainingMilliseconds = [int][Math]::Ceiling(($sampleStarted + $IntervalSeconds - $clock.Elapsed.TotalSeconds) * 1000)
    if ($i -lt $Samples -and $remainingMilliseconds -gt 0) {
        Start-Sleep -Milliseconds $remainingMilliseconds
    }
}

if (!$records.Count) { throw 'Khong co mau hop le tu tien trinh da chon.' }
$summary = [ordered]@{}
foreach ($category in $categories) {
    $metrics = [ordered]@{}
    foreach ($property in @('WorkingSetPrivateMiB', 'PrivateBytesMiB', 'CpuPercent')) {
        $metrics[$property] = Get-MetricSummary -Values @($records | ForEach-Object { $_.Groups[$category].$property })
    }
    $summary[$category] = $metrics
}
Write-Host ("App WS-Private median {0} MiB | p95 {1} MiB | peak {2} MiB" -f
    $summary.App.WorkingSetPrivateMiB.Median, $summary.App.WorkingSetPrivateMiB.P95, $summary.App.WorkingSetPrivateMiB.Peak)
$appCounters = if ($counterPath) { Get-AppCounterSummary -First $firstCounters -Last $lastCounters -ProcessStartedMs $rootStartedMs }
if ($counterPath -and !$appCounters) {
    Write-Warning 'Chua co hai mau bo dem ung dung khac thoi diem.'
}
if ($OutputJson) {
    $report = [ordered]@{
        RootProcessId = $root.Id
        ExecutablePath = $root.Path
        LogicalCpuCount = $cpuCount
        SamplesRequested = $Samples
        SamplesRecorded = $records.Count
        Summary = $summary
        AppCounters = $appCounters
        Samples = $records
    }
    $json = $report | ConvertTo-Json -Depth 8
    [System.IO.File]::WriteAllText([System.IO.Path]::GetFullPath($OutputJson), $json)
}

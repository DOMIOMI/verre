#!/usr/bin/env pwsh
#Requires -Version 7.4
# Measures the idle resource use of a Verre core. See scripts/bench/README.md.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Exe,
    [string]$Label,
    # The commit the binary was built from.
    [string]$Commit,
    [string[]]$Phases = @('cold', 'warm', 'client'),
    [int]$Samples = 5,
    [int]$IdleSeconds = 120,
    # Long enough for a core to let go of what the client looked at.
    [int]$ClosedWaitSeconds = 150,
    [int]$SettleTimeoutSeconds = 1800,
    # A data folder whose index.db is copied in first, to skip the full indexing.
    [string]$SeedHome,
    [string]$SaveHome,
    [string]$OutDir
)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Only the Windows probes exist so far; add platform equivalents of windows.ps1.' }
. (Join-Path $PSScriptRoot 'windows.ps1')
. (Join-Path $PSScriptRoot 'client.ps1')

# `pwsh -File` passes a list as one comma-separated string.
$Phases = @($Phases -split ',')
if ($Phases | Where-Object { $_ -notin 'cold', 'warm', 'client' }) { throw 'Phases are cold, warm and client' }
$Exe = (Resolve-Path $Exe).Path
$desktop = [IO.Path]::GetFileNameWithoutExtension($Exe) -like 'verre-desktop*'
if (-not $Label) { $Label = [IO.Path]::GetFileNameWithoutExtension($Exe) }
if (-not $Commit) { $Commit = (git -C $PSScriptRoot rev-parse --short HEAD) }
if (-not $OutDir) { $OutDir = Join-Path $PSScriptRoot '..\..\bench\results' }

$work = Join-Path ([IO.Path]::GetTempPath()) "verre-bench-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
$dataDir = Join-Path $work 'home'
$logDir = Join-Path $work 'logs'
New-Item -ItemType Directory -Force $dataDir, $logDir | Out-Null
if ($SeedHome) {
    Get-ChildItem $SeedHome -Filter 'index.db*' | Copy-Item -Destination $dataDir
}

# Variables an agent session around this script sets would change what the core and the agents it
# starts do. Ones the user set for their account or machine stay.
$sessionVariables = @(Get-ChildItem env: | ForEach-Object Name | Where-Object {
        $_ -match '^(CLAUDE|CODEX_|KIRO_|VERRE_)' -and
        -not [Environment]::GetEnvironmentVariable($_, 'User') -and
        -not [Environment]::GetEnvironmentVariable($_, 'Machine')
    })

$script:group = $null
$script:process = $null

function Start-Core {
    $script:group = New-BenchGroup
    $arguments = if ($desktop) { @('--new-instance') } else { @('serve') }
    Remove-Item (Join-Path $dataDir 'state.json') -ErrorAction SilentlyContinue
    $script:process = Start-InBenchGroup $script:group $Exe $arguments @{ VERRE_HOME = $dataDir } $sessionVariables $logDir
    $deadline = (Get-Date).AddSeconds(60)
    while ($true) {
        try {
            $state = Get-Content (Join-Path $dataDir 'state.json') -Raw | ConvertFrom-Json
            [void](Invoke-RestMethod "http://127.0.0.1:$($state.port)/api/health" -TimeoutSec 2)
            break
        } catch {
            if ($script:process.HasExited -or (Get-Date) -gt $deadline) {
                $stderr = Get-Content (Join-Path $logDir 'stderr.txt') -Raw -ErrorAction SilentlyContinue
                throw "The core did not start: $stderr"
            }
            Start-Sleep -Milliseconds 200
        }
    }
}

function Stop-Core {
    if (-not $script:process) { return @() }
    $survivors = @(Stop-BenchGroup $script:group $script:process.Id)
    $script:process = $null
    $survivors
}

function Get-DataSignature {
    (@('index.db', 'index.db-wal', 'logs\core.log') | ForEach-Object {
            $file = [IO.FileInfo]::new((Join-Path $dataDir $_))
            if ($file.Exists) { "$($file.Length),$($file.LastWriteTimeUtc.Ticks)" } else { '-' }
        }) -join ';'
}

# Settled: for 30 seconds in a row the process used under half a CPU second per 5 seconds and
# neither the index nor the log changed.
function Wait-Settled {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $previous = Get-BenchSample $script:process.Id -Cheap
    $signature = Get-DataSignature
    $quiet = 0
    $reported = 0
    while ($watch.Elapsed.TotalSeconds -lt $SettleTimeoutSeconds) {
        Start-Sleep -Seconds 5
        $sample = Get-BenchSample $script:process.Id -Cheap
        $next = Get-DataSignature
        $busy = $sample.cpuSeconds - $previous.cpuSeconds
        if ($busy -lt 0.5 -and $next -eq $signature) { $quiet++ } else { $quiet = 0 }
        $previous = $sample
        $signature = $next
        if ($quiet -ge 6) { break }
        if ($watch.Elapsed.TotalSeconds - $reported -ge 60) {
            $reported = $watch.Elapsed.TotalSeconds
            Write-Host ("  settling: {0:n0} s, {1:n0} CPU s" -f $reported, $sample.cpuSeconds)
        }
    }
    $lines = @()
    $log = Join-Path $dataDir 'logs\core.log'
    if (Test-Path $log) {
        # Only the counts: other lines can name sessions and folders.
        $lines = @(Select-String -Path $log -Pattern 'History \S+: \d+ sessions, \d+ transcripts indexed, \d+ failed \([^)]*\)' |
                ForEach-Object { $_.Matches[0].Value })
    }
    [ordered]@{
        settled    = $quiet -ge 6
        seconds    = [math]::Round($watch.Elapsed.TotalSeconds)
        cpuSeconds = $previous.cpuSeconds
        indexLog   = $lines
    }
}

function Get-Median {
    param([double[]]$Values)
    $sorted = @($Values | Sort-Object)
    $middle = [int][math]::Floor($sorted.Count / 2)
    if ($sorted.Count % 2) { $sorted[$middle] } else { ($sorted[$middle - 1] + $sorted[$middle]) / 2 }
}

function Measure-Core {
    param([int]$Seconds, [scriptblock]$Pause = { param($s) Start-Sleep -Seconds $s })
    $taken = @()
    $clock = [Diagnostics.Stopwatch]::StartNew()
    for ($i = 0; $i -lt $Samples; $i++) {
        $due = $Seconds * $i / [math]::Max(1, $Samples - 1)
        $wait = [int][math]::Round($due - $clock.Elapsed.TotalSeconds)
        if ($wait -gt 0) { & $Pause $wait }
        $taken += , (Get-BenchSample $script:process.Id)
    }
    $first = $taken[0]
    $last = $taken[-1]
    $span = ([datetime]$last.at - [datetime]$first.at).TotalSeconds
    $summary = [ordered]@{}
    foreach ($key in 'threads', 'privateBytes', 'privateWorkingSet', 'workingSet', 'handles') {
        $summary[$key] = [int64](Get-Median ($taken | ForEach-Object { $_[$key] }))
    }
    $summary.windowSeconds = [math]::Round($span, 1)
    $summary.cpuSeconds = [math]::Round($last.cpuSeconds - $first.cpuSeconds, 3)
    $summary.cpuPercentOfOneCore = [math]::Round(100 * $summary.cpuSeconds / [math]::Max(1, $span), 3)
    $summary.readBytesPerSecond = [int64](($last.readBytes - $first.readBytes) / [math]::Max(1, $span))
    # Where the wakeups come from: switches per second of the threads alive at both ends.
    $names = Get-BenchThreadNames $script:process.Id
    $count = @{}
    $wakeups = @{}
    $total = 0
    foreach ($id in $names.Keys) {
        $name = $names[$id]
        $count[$name] = 1 + $count[$name]
        # A thread started during the window counts from zero; one that exited is not seen.
        if ($last.threadSwitches.ContainsKey($id)) {
            $rate = ($last.threadSwitches[$id] - [int64]$first.threadSwitches[$id]) / [math]::Max(1, $span)
            $wakeups[$name] = $wakeups[$name] + $rate
            $total += $rate
        }
    }
    foreach ($name in @($wakeups.Keys)) { $wakeups[$name] = [math]::Round($wakeups[$name], 1) }
    foreach ($sample in $taken) { $sample.Remove('threadSwitches') }
    $summary.contextSwitchesPerSecond = [math]::Round($total, 1)
    $summary.children = @($last.children | ForEach-Object { $_.name })
    $summary.childPrivateBytes = [int64](($last.children | ForEach-Object { $_.privateBytes } | Measure-Object -Sum).Sum)
    [ordered]@{
        summary                   = $summary
        threadNames               = $count
        switchesPerSecondByThread = $wakeups
        memoryMap                 = Get-BenchMemoryMap $script:process.Id
        samples                   = $taken
    }
}

function Show-Result {
    param($Name, $Result)
    $s = $Result.summary
    Write-Host ("  {0}: {1} threads, {2:n1} MB private, {3:n1} MB private WS, {4} handles, {5}% CPU, {6} switches/s, {7} children" -f `
            $Name, $s.threads, ($s.privateBytes / 1MB), ($s.privateWorkingSet / 1MB), $s.handles, `
            $s.cpuPercentOfOneCore, $s.contextSwitchesPerSecond, $s.children.Count)
}

$report = [ordered]@{
    schema     = 1
    label      = $Label
    commit     = $Commit
    binary     = [ordered]@{
        name   = [IO.Path]::GetFileName($Exe)
        kind   = if ($desktop) { 'desktop' } else { 'serve' }
        bytes  = (Get-Item $Exe).Length
        sha256 = (Get-FileHash $Exe -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    machine    = Get-BenchMachine
    startedAt  = (Get-Date).ToUniversalTime().ToString('o')
    settings   = [ordered]@{
        samples = $Samples; idleSeconds = $IdleSeconds; closedWaitSeconds = $ClosedWaitSeconds; seeded = [bool]$SeedHome
    }
    phases     = [ordered]@{}
    survivors  = @()
}

try {
    Write-Host "Benchmarking $Label ($Commit)"
    $startedCore = $false
    foreach ($phase in 'cold', 'warm') {
        if ($Phases -notcontains $phase) { continue }
        $report.survivors += @(Stop-Core)
        Start-Core
        $startedCore = $true
        $settle = Wait-Settled
        $measured = Measure-Core $IdleSeconds
        $measured.settle = $settle
        $measured.indexBytes = (Get-Item (Join-Path $dataDir 'index.db')).Length
        $report.phases[$phase] = $measured
        Show-Result $phase $measured
    }
    if ($Phases -contains 'client') {
        if (-not $startedCore) {
            Start-Core
            [void](Wait-Settled)
        }
        $client = Connect-Verre $dataDir
        [void](Invoke-Verre $client 'app.presence' @{ visible = $true })
        $threads = @()
        $cursor = $null
        $timer = [Diagnostics.Stopwatch]::StartNew()
        do {
            $params = @{ limit = 200 }
            if ($cursor) { $params.cursor = $cursor }
            $page = Invoke-Verre $client 'threads.list' $params
            $threads += $page.threads
            $cursor = $page.nextCursor
        } while ($cursor)
        $listSeconds = [math]::Round($timer.Elapsed.TotalSeconds, 2)
        $target = Select-LongThread $threads
        if (-not $target) { throw 'No Claude Code or Codex thread to open' }
        $timer.Restart()
        $open = Invoke-Verre $client 'threads.open' @{ threadId = $target.id; collapsed = $true }
        $openSeconds = [math]::Round($timer.Elapsed.TotalSeconds, 2)
        $items = @($open.items)
        $more = $open.hasMore
        $loaded = $items.Count
        $before = if ($items.Count) { $items[0].ordinal } else { 0 }
        while ($more) {
            $page = Invoke-Verre $client 'threads.items' @{ threadId = $target.id; before = $before; limit = 200; collapsed = $true }
            $items = @($page.items)
            if (-not $items.Count) { break }
            $loaded += $items.Count
            $before = $items[0].ordinal
            $more = $page.hasMore
        }
        Wait-Verre $client 10
        $connected = Measure-Core 30 { param($s) Wait-Verre $client $s }
        $connected.opened = [ordered]@{
            listedThreads   = $threads.Count
            agentId         = $target.agentId
            transcriptBytes = $target.bytes
            items           = $loaded
            listSeconds     = $listSeconds
            openSeconds     = $openSeconds
        }
        $report.phases.connected = $connected
        Show-Result 'connected' $connected
        [void](Invoke-Verre $client 'threads.close' @{ threadId = $target.id })
        Disconnect-Verre $client
        Start-Sleep -Seconds $ClosedWaitSeconds
        $closed = Measure-Core $IdleSeconds
        $report.phases.closed = $closed
        Show-Result 'closed' $closed
    }
} finally {
    $report.survivors += @(Stop-Core)
    if ($SaveHome -and (Test-Path (Join-Path $dataDir 'index.db'))) {
        New-Item -ItemType Directory -Force $SaveHome | Out-Null
        Get-ChildItem $dataDir -Filter 'index.db*' | Copy-Item -Destination $SaveHome -Force
    }
    foreach ($attempt in 1..10) {
        try { Remove-Item $work -Recurse -Force; break } catch { Start-Sleep -Milliseconds 500 }
    }
    if (Test-Path $work) { Write-Warning "Could not remove $work" }
}

$report.finishedAt = (Get-Date).ToUniversalTime().ToString('o')
New-Item -ItemType Directory -Force $OutDir | Out-Null
$file = Join-Path $OutDir ("{0}-{1}.json" -f (Get-Date -Format 'yyyyMMdd-HHmmss'), $Label)
$report | ConvertTo-Json -Depth 8 | Set-Content $file -Encoding utf8NoBOM
Write-Host "Results: $file"
if ($report.survivors.Count) { Write-Warning "Processes left running: $($report.survivors -join ', ')" }

#!/usr/bin/env pwsh
#Requires -Version 7.4
# Medians (and ranges) of one or more gui.ps1 result files, as a Markdown table.
[CmdletBinding()]
param([Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Results)

$ErrorActionPreference = 'Stop'

function Get-Stat($Values) {
    $sorted = @($Values | Where-Object { $null -ne $_ } | ForEach-Object { [double]$_ } | Sort-Object)
    if (-not $sorted.Count) { return $null }
    $middle = [int][math]::Floor($sorted.Count / 2)
    $median = if ($sorted.Count % 2) { $sorted[$middle] } else { ($sorted[$middle - 1] + $sorted[$middle]) / 2 }
    [pscustomobject]@{ Median = $median; Min = $sorted[0]; Max = $sorted[-1]; Count = $sorted.Count }
}

function Format-Stat($Values, [double]$Scale = 1, [int]$Digits = 0) {
    $stat = Get-Stat $Values
    if (-not $stat) { return '–' }
    $f = "N$Digits"
    '{0} ({1}–{2})' -f ($stat.Median / $Scale).ToString($f), ($stat.Min / $Scale).ToString($f), ($stat.Max / $Scale).ToString($f)
}

foreach ($file in $Results) {
    $report = Get-Content $file -Raw | ConvertFrom-Json -Depth 20
    $labels = @($report.builds.PSObject.Properties.Name)
    "`n### $(Split-Path $file -Leaf)`n"
    "| median (min–max) | $($labels -join ' | ') |"
    "|---|$('---|' * $labels.Count)"
    $b = @{}
    foreach ($label in $labels) { $b[$label] = $report.builds.$label }
    function Row($Name, $Pick, [double]$Scale = 1, [int]$Digits = 0) {
        "| $Name | $(($labels | ForEach-Object { Format-Stat (& $Pick $b[$_]) $Scale $Digits }) -join ' | ') |"
    }
    Row 'exe, MB' { param($x) $x.exeBytes } 1MB 1
    if ($b[$labels[0]].cold.Count) {
        Row 'cold start: window shown, ms' { param($x) $x.cold.windowMs }
        Row 'cold start: content visible, ms' { param($x) $x.cold.contentMs }
    }
    if ($b[$labels[0]].sessions.Count) {
        foreach ($state in @(@('start page', 'startMemory'), @('conversation open', 'openMemory'), @('after scrolling', 'scrolledMemory'), @('after 5 min idle', 'longIdleMemory'))) {
            $key = $state[1]
            if (-not $b[$labels[0]].sessions[0].$key) { continue }
            Row "$($state[0]): private working set, MB" { param($x) $x.sessions.$key.privateWorkingSet } 1MB
            Row "$($state[0]): private bytes (commit), MB" { param($x) $x.sessions.$key.privateBytes } 1MB
            Row "$($state[0]): GPU dedicated, MB" { param($x) $x.sessions.$key.gpuDedicated } 1MB
        }
        Row 'processes (start page)' { param($x) $x.sessions.startMemory.processes }
        Row 'threads (start page)' { param($x) $x.sessions.startMemory.threads }
        Row 'idle start page: CPU, % of one core' { param($x) $x.sessions.startIdle.cpuPercentOfOneCore } 1 2
        Row 'idle start page: wakeups/s' { param($x) $x.sessions.startIdle.wakeupsPerSecond }
        if ($b[$labels[0]].sessions[0].longIdle) {
            Row 'idle after use (minute 5): CPU, % of one core' { param($x) $x.sessions.longIdle.cpuPercentOfOneCore } 1 2
            Row 'idle after use (minute 5): wakeups/s' { param($x) $x.sessions.longIdle.wakeupsPerSecond }
        }
        Row 'open: first frame like the final one, ms' { param($x) $x.sessions.open.matchMs }
        Row 'open: last visible change, ms' { param($x) $x.sessions.open.lastChangeMs }
        Row 'open: CPU, s' { param($x) $x.sessions.open.cpuSeconds } 1 2
        foreach ($direction in 'up', 'down') {
            Row "scroll $direction`: frames drawn for 300 notches" { param($x) $x.sessions.scroll.$direction.frames }
            Row "scroll $direction`: frame gap p50, ms" { param($x) $x.sessions.scroll.$direction.gapP50Ms } 1 1
            Row "scroll $direction`: frame gap p95, ms" { param($x) $x.sessions.scroll.$direction.gapP95Ms } 1 1
            Row "scroll $direction`: longest gap, ms" { param($x) $x.sessions.scroll.$direction.gapMaxMs } 1 1
            Row "scroll $direction`: CPU, s" { param($x) $x.sessions.scroll.$direction.cpuSeconds } 1 2
        }
        Row 'typing: key to frame, ms (all keys)' { param($x) $x.sessions.typing.latenciesMs } 1 1
        Row 'typing: keys with no frame within 1 s' { param($x) $x.sessions.typing.missed }
    }
}

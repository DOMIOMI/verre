#!/usr/bin/env pwsh
#Requires -Version 7.4
# Measures the desktop app as a user sees it: start, opening and scrolling a long conversation,
# typing, and the memory, CPU and wakeups of its whole process tree. See scripts/bench/README.md.
[CmdletBinding()]
param(
    # One or more "label=path\to\app.exe". A name other than verre-desktop.exe runs beside an
    # installed Verre; runs of the builds are interleaved.
    [Parameter(Mandatory)][string[]]$Builds,
    [Parameter(Mandatory)][string]$Probe,
    # Holds the synthetic history, the isolated homes and the reference screenshots.
    [string]$Work = (Join-Path ([IO.Path]::GetTempPath()) 'verre-gui-bench'),
    [string[]]$Phases = @('cold', 'session'),
    [int]$ColdRuns = 10,
    [int]$Runs = 3,
    [int]$IdleSeconds = 30,
    # 0 leaves out the sample after a long idle.
    [int]$LongIdleSeconds = 300,
    [int]$Turns = 500,
    # The folder the synthetic conversation says it ran in.
    [string]$Project,
    [int]$WheelNotches = 300,
    [switch]$Prepare,
    # Client coordinates in the 1280x820 window.
    # The project row and its conversation in the sidebar.
    [int[]]$ExpandAt = @(100, 144),
    [int[]]$ThreadAt = @(110, 178),
    [int[]]$ScrollAt = @(760, 380),
    [int[]]$ComposerAt = @(600, 745),
    [int[]]$ComposerBox = @(405, 722, 1060, 775),
    [string]$Name = 'gui',
    [string]$OutDir
)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Windows only' }
. (Join-Path $PSScriptRoot 'windows.ps1')
$Phases = @($Phases -split ',')
$Builds = @($Builds -split ',')
if (-not $OutDir) { $OutDir = Join-Path $PSScriptRoot '..\..\bench\results' }
$Probe = (Resolve-Path $Probe).Path
$targets = foreach ($entry in $Builds) {
    $label, $path = $entry -split '=', 2
    [pscustomobject]@{ Label = $label; Exe = (Resolve-Path $path).Path }
}

$user = Join-Path $Work 'user'
if (-not $Project) {
    $Project = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
    # The sidebar folds sessions in scratch and temp folders away; take the nearest folder that is
    # neither. It is only named in the synthetic history and read, never written.
    while ($Project -match '[\\/](\.orchestra|\.verre|temp)([\\/]|$)') { $Project = Split-Path $Project }
}
New-Item -ItemType Directory -Force (Join-Path $user 'AppData\Roaming'), (Join-Path $user 'AppData\Local'), (Join-Path $user 'Temp') | Out-Null
# Nothing of the real account may reach the app: no agent home, no agent on PATH, no built-in agent.
$isolated = @{
    USERPROFILE       = $user
    HOME              = $user
    APPDATA           = Join-Path $user 'AppData\Roaming'
    LOCALAPPDATA      = Join-Path $user 'AppData\Local'
    CODEX_HOME        = Join-Path $user '.codex'
    CLAUDE_CONFIG_DIR = Join-Path $user '.claude'
    DSH_HOME          = Join-Path $user '.dsh'
    PATH              = 'C:\Windows\System32;C:\Windows'
    # The work folder is usually under the real TEMP, which the app would list as a temporary folder.
    TEMP              = Join-Path $user 'Temp'
    TMP               = Join-Path $user 'Temp'
}
$disabled = 'codex', 'deepseek', 'antigravity', 'devin', 'kiro', 'gemini', 'opencode', 'cursor', 'copilot', 'goose',
    'cline', 'kimi', 'qwen-code', 'droid', 'amp', 'auggie', 'vibe', 'kilo', 'grok', 'codebuddy', 'pi', 'trae', 'rovo'

function Initialize-History {
    $script:history = Join-Path $Work 'history.json'
    if (Test-Path $script:history) { return }
    $made = & node (Join-Path $PSScriptRoot 'gen-history.mjs') $isolated.CLAUDE_CONFIG_DIR $project $Turns
    Set-Content $script:history $made
}

function Get-Paths($Build) {
    [pscustomobject]@{
        Run   = Join-Path $Work "run\$($Build.Label)"
        Seed  = Join-Path $Work "seed\$($Build.Label)"
        Start = Join-Path $Work "seed\$($Build.Label)-start.bmp"
        Open  = Join-Path $Work "seed\$($Build.Label)-open.bmp"
    }
}

function Copy-Home($From, $To) {
    robocopy $From $To /MIR /NFL /NDL /NJH /NJS /NP /R:5 /W:1 | Out-Null
    if ($LASTEXITCODE -ge 8) { throw "Could not copy $From to $To" }
}

function Start-App($Build, $Data) {
    $info = [Diagnostics.ProcessStartInfo]::new($Probe)
    $info.UseShellExecute = $false
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.WorkingDirectory = $Work
    foreach ($key in @($info.Environment.Keys)) {
        if ($key -match '^(CLAUDE|CODEX|KIRO|VERRE|ANTHROPIC|OPENAI|GEMINI|DEVIN|WEBVIEW2|GPUI)') { [void]$info.Environment.Remove($key) }
    }
    foreach ($key in $isolated.Keys) { $info.Environment[$key] = $isolated[$key] }
    $info.Environment['VERRE_HOME'] = $Data
    $script:probeProcess = [Diagnostics.Process]::Start($info)
}

function Send($Command, [switch]$AllowError) {
    $script:probeProcess.StandardInput.WriteLine($Command)
    $line = $script:probeProcess.StandardOutput.ReadLine()
    if (-not $line) { throw "The probe died: $($script:probeProcess.StandardError.ReadToEnd())" }
    $answer = $line | ConvertFrom-Json
    if ($answer.error -and -not $AllowError) { throw "${Command}: $line" }
    $answer
}

# Neither app remembers an unfolded project, and a click into a fresh window may only focus it or
# set the state it already shows, so click the project until its conversation appears.
function Show-Thread {
    $x, $y = $ThreadAt
    foreach ($attempt in 1..5) {
        if ((Send "ink 40 $($y - 8) 150 $($y + 8)").pixels -gt 60) { return }
        [void](Send "click $($ExpandAt -join ' ')")
        Start-Sleep -Seconds 2
    }
    throw 'The project did not unfold'
}

function Stop-App {
    if (-not $script:probeProcess) { return }
    try { $script:probeProcess.StandardInput.WriteLine('quit') } catch {}
    if (-not $script:probeProcess.WaitForExit(15000)) { $script:probeProcess.Kill($true) }
    $script:probeProcess = $null
    Start-Sleep -Milliseconds 800
}

# The app and everything it started, without the fake agent: per-process memory and counters.
function Get-TreeSample([int]$Root) {
    $agents = @{}
    $gpu = @{}
    foreach ($row in Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -ErrorAction SilentlyContinue) {
        if ($row.Name -match '^pid_(\d+)_') { $gpu[[int]$Matches[1]] += [int64]$row.DedicatedUsage }
    }
    $members = @(Get-CimInstance Win32_Process -Filter "ProcessId=$Root") + @(Get-BenchDescendants $Root)
    $processes = foreach ($member in $members) {
        # Agents are not part of the app.
        if ($member.Name -eq 'node.exe' -or $agents[[int]$member.ParentProcessId]) { $agents[[int]$member.ProcessId] = $true; continue }
        $live = Get-Process -Id $member.ProcessId -ErrorAction SilentlyContinue
        if (-not $live) { continue }
        try { $counters = [VerreBench.Native]::ProcessCounters($member.ProcessId) } catch { continue }
        $switches = @{}
        for ($i = 1; $i -lt $counters.Count; $i += 2) { $switches[$counters[$i]] = $counters[$i + 1] }
        $command = (Get-CimInstance Win32_Process -Filter "ProcessId=$($member.ProcessId)" -Property CommandLine).CommandLine
        $kind = if ($command -match '--type=([\w-]+)') { $Matches[1] } elseif ($member.ProcessId -eq $Root) { 'app' } elseif ($member.Name -eq 'msedgewebview2.exe') { 'browser' } else { '' }
        [ordered]@{
            name              = $member.Name
            kind              = $kind
            pid               = [int]$member.ProcessId
            privateWorkingSet = $counters[0]
            privateBytes      = $live.PrivateMemorySize64
            gpuDedicated      = [int64]$gpu[[int]$member.ProcessId]
            threads           = $live.Threads.Count
            cpuSeconds        = $live.TotalProcessorTime.TotalSeconds
            switches          = $switches
        }
    }
    [pscustomobject]@{ At = [Diagnostics.Stopwatch]::GetTimestamp(); Processes = @($processes) }
}

function Get-Memory($Sample) {
    $sum = { param($key) [int64](($Sample.Processes | ForEach-Object { $_[$key] } | Measure-Object -Sum).Sum) }
    [ordered]@{
        privateWorkingSet = & $sum 'privateWorkingSet'
        privateBytes      = & $sum 'privateBytes'
        gpuDedicated      = & $sum 'gpuDedicated'
        threads           = & $sum 'threads'
        processes         = $Sample.Processes.Count
        byProcess         = @($Sample.Processes | ForEach-Object {
                [ordered]@{ name = $_.name; kind = $_.kind; privateWorkingSet = $_.privateWorkingSet; privateBytes = $_.privateBytes; gpuDedicated = $_.gpuDedicated }
            })
    }
}

# CPU time and context switches (each is a wakeup of an idle thread) between two samples.
function Get-Rate($Before, $After) {
    $seconds = ($After.At - $Before.At) / [Diagnostics.Stopwatch]::Frequency
    $old = @{}
    foreach ($p in $Before.Processes) { $old[$p.pid] = $p }
    $cpu = 0.0
    $switches = 0.0
    foreach ($p in $After.Processes) {
        $was = $old[$p.pid]
        $cpu += $p.cpuSeconds - $(if ($was) { $was.cpuSeconds } else { 0 })
        foreach ($thread in $p.switches.Keys) {
            $switches += $p.switches[$thread] - $(if ($was) { [int64]$was.switches[$thread] } else { 0 })
        }
    }
    [ordered]@{
        seconds             = [math]::Round($seconds, 1)
        cpuSeconds          = [math]::Round($cpu, 3)
        cpuPercentOfOneCore = [math]::Round(100 * $cpu / $seconds, 2)
        wakeupsPerSecond    = [math]::Round($switches / $seconds, 1)
    }
}

function Measure-Window([int]$Root, [int]$Seconds) {
    $before = Get-TreeSample $Root
    Start-Sleep -Seconds $Seconds
    Get-Rate $before (Get-TreeSample $Root)
}

function Initialize-Build($Build) {
    $paths = Get-Paths $Build
    if (-not $Prepare -and (Test-Path $paths.Open)) { return }
    Remove-Item $paths.Run, $paths.Seed -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $paths.Run, $paths.Seed | Out-Null
    $agents = @{}
    foreach ($id in $disabled) { $agents[$id] = @{ enabled = $false; binaryPath = Join-Path $Work "no-binary\$id.exe" } }
    # Claude Code stays enabled so its history is listed, with a binary that does not exist: Verre
    # also searches the PATH saved in the registry, which the narrowed PATH does not cover.
    $agents['claude'] = @{ enabled = $true; binaryPath = Join-Path $Work 'no-binary\claude.exe' }
    @{ agents = $agents } | ConvertTo-Json -Depth 6 | Set-Content (Join-Path $paths.Run 'config.json') -Encoding utf8NoBOM
    # The first start indexes the history and fills the WebView's caches.
    Start-App $Build $paths.Run
    [void](Send "launch $($Build.Exe)")
    [void](Send 'window 30000')
    Start-Sleep -Seconds 25
    Stop-App
    Copy-Home $paths.Run $paths.Seed
    # The reference screenshots come from the same state every measured run starts from.
    Copy-Home $paths.Seed $paths.Run
    Start-App $Build $paths.Run
    [void](Send "launch $($Build.Exe)")
    $window = Send 'window 30000'
    Start-Sleep -Seconds 10
    [void](Send "shot $($paths.Start)")
    Show-Thread
    [void](Send "click $($ThreadAt -join ' ')")
    Start-Sleep -Seconds 10
    [void](Send "shot $($paths.Open)")
    Stop-App
    if (Test-Path (Join-Path $isolated.CLAUDE_CONFIG_DIR '.claude.json')) { throw 'A real Claude Code ran in the isolated home' }
    Write-Host "  prepared $($Build.Label): client $($window.clientWidth)x$($window.clientHeight) at $($window.dpi) dpi"
}

function Measure-Cold($Build) {
    $paths = Get-Paths $Build
    Copy-Home $paths.Seed $paths.Run
    Start-App $Build $paths.Run
    try {
        [void](Send "ref $($paths.Start)")
        [void](Send "launch $($Build.Exe)")
        $window = Send 'window 30000'
        $content = Send 'await-ref 20000 50' -AllowError
        [ordered]@{ windowMs = $window.ms; contentMs = $content.ms; offReference = $content.offReference; clientWidth = $window.clientWidth; clientHeight = $window.clientHeight; dpi = $window.dpi }
    } finally { Stop-App }
}

function Measure-Session($Build) {
    $paths = Get-Paths $Build
    Copy-Home $paths.Seed $paths.Run
    Start-App $Build $paths.Run
    $result = [ordered]@{}
    try {
        $root = (Send "launch $($Build.Exe)").pid
        [void](Send 'window 30000')
        [void](Send 'settle 3000 30000')
        Start-Sleep -Seconds 15
        $result.startMemory = Get-Memory (Get-TreeSample $root)
        $result.startIdle = Measure-Window $root $IdleSeconds

        Show-Thread
        [void](Send 'settle 2000 15000')
        [void](Send "ref $($paths.Open)")
        $before = Get-TreeSample $root
        [void](Send "click $($ThreadAt -join ' ')")
        $match = Send 'await-ref 30000 50' -AllowError
        $settle = Send 'settle 2000 30000'
        if ($null -eq $match.ms) { throw "The opened conversation never matched its reference ($($match.offReference))" }
        $result.open = [ordered]@{ matchMs = $match.ms; lastChangeMs = $settle.lastChangeMs; offReference = $match.offReference }
        $result.open.cpuSeconds = (Get-Rate $before (Get-TreeSample $root)).cpuSeconds
        Start-Sleep -Seconds 10
        $result.openMemory = Get-Memory (Get-TreeSample $root)

        $scroll = [ordered]@{}
        foreach ($direction in @(@('up', 120), @('down', -120))) {
            $before = Get-TreeSample $root
            if ($direction[0] -eq 'down') { [void](Send 'mark') }
            $frames = Send "wheel $($ScrollAt -join ' ') $($direction[1]) $WheelNotches 16"
            $rate = Get-Rate $before (Get-TreeSample $root)
            $frames | Add-Member cpuSeconds $rate.cpuSeconds
            # Input can be lost, for example to someone using the machine; such a run is repeated.
            if ($frames.frames -lt $WheelNotches / 2) { throw "Scrolling $($direction[0]) drew only $($frames.frames) frames" }
            $scroll[$direction[0]] = $frames
            [void](Send 'settle 2000 30000')
        }
        # Frame counts alone miss jumps when older pages are inserted above the viewport.
        $returned = Send 'await-ref 1000 100' -AllowError
        if ($null -eq $returned.ms) { throw "Scrolling back never reached the latest messages ($($returned.offReference))" }
        $result.scroll = $scroll
        Start-Sleep -Seconds 10
        $result.scrolledMemory = Get-Memory (Get-TreeSample $root)
        [void](Send "shot $($Work)\$($Build.Label)-scrolled.bmp")

        [void](Send "click $($ComposerAt -join ' ')")
        Start-Sleep -Seconds 1
        $result.typing = Send "type $($ComposerBox -join ' ') thequickbrownfoxjumpsoverthelazydog"
        [void](Send "shot $($Work)\$($Build.Label)-typed.bmp")

        if ($LongIdleSeconds) {
            Start-Sleep -Seconds ([math]::Max(0, $LongIdleSeconds - 60))
            $result.longIdle = Measure-Window $root 60
            $result.longIdleMemory = Get-Memory (Get-TreeSample $root)
        }
        $result
    } finally { Stop-App }
}

Initialize-History
$report = [ordered]@{
    schema    = 1
    kind      = 'gui'
    machine   = Get-BenchMachine
    gpu       = @(Get-CimInstance Win32_VideoController | Where-Object CurrentHorizontalResolution | ForEach-Object { "$($_.Name) driver $($_.DriverVersion), $($_.CurrentHorizontalResolution)x$($_.CurrentVerticalResolution)@$($_.CurrentRefreshRate)" })
    webview2  = (Get-ChildItem 'C:\Program Files (x86)\Microsoft\EdgeWebView\Application' -Directory -ErrorAction SilentlyContinue | Where-Object Name -Match '^\d' | Sort-Object { [version]$_.Name } | Select-Object -Last 1).Name
    history   = Get-Content (Join-Path $Work 'history.json') -Raw | ConvertFrom-Json
    settings  = [ordered]@{ coldRuns = $ColdRuns; runs = $Runs; idleSeconds = $IdleSeconds; longIdleSeconds = $LongIdleSeconds; wheelNotches = $WheelNotches; wheelIntervalMs = 16 }
    startedAt = (Get-Date).ToUniversalTime().ToString('o')
    builds    = [ordered]@{}
}
$file = Join-Path $OutDir ("{0}-{1}.json" -f (Get-Date -Format 'yyyyMMdd-HHmmss'), $Name)
New-Item -ItemType Directory -Force $OutDir | Out-Null
function Save-Report { $report | ConvertTo-Json -Depth 10 | Set-Content $file -Encoding utf8NoBOM }

try {
    foreach ($build in $targets) {
        Initialize-Build $build
        $report.builds[$build.Label] = [ordered]@{
            exeBytes = (Get-Item $build.Exe).Length
            sha256   = (Get-FileHash $build.Exe -Algorithm SHA256).Hash.ToLowerInvariant()
            cold     = @()
            sessions = @()
            failedRuns = @()
        }
    }
    if ($Phases -contains 'cold') {
        foreach ($run in 1..$ColdRuns) {
            foreach ($build in $targets) {
                $one = Measure-Cold $build
                $report.builds[$build.Label].cold += $one
                Write-Host ("  cold {0} #{1}: window {2} ms, content {3} ms" -f $build.Label, $run, $one.windowMs, $one.contentMs)
            }
            Save-Report
        }
    }
    if ($Phases -contains 'session') {
        foreach ($run in 1..$Runs) {
            foreach ($build in $targets) {
                $one = $null
                foreach ($attempt in 1..3) {
                    try { $one = Measure-Session $build; break }
                    catch {
                        Write-Host "  session $($build.Label) #$run attempt $attempt failed: $_"
                        $report.builds[$build.Label].failedRuns += "#$run attempt ${attempt}: $_"
                    }
                }
                if (-not $one) { continue }
                $report.builds[$build.Label].sessions += $one
                Write-Host ("  session {0} #{1}: open {2} ms, {3}/{4} frames scrolling, {5:n0} MB start, {6:n0} MB open" -f `
                        $build.Label, $run, $one.open.matchMs, $one.scroll.up.frames, $one.scroll.down.frames, `
                    ($one.startMemory.privateWorkingSet / 1MB), ($one.openMemory.privateWorkingSet / 1MB))
                Save-Report
            }
        }
    }
} finally {
    Stop-App
    $report.finishedAt = (Get-Date).ToUniversalTime().ToString('o')
    Save-Report
    Write-Host "Results: $file"
}

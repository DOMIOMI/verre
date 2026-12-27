# Measures one prototype on Windows and writes the raw runs and medians as JSON.
# Nothing is typed or clicked: every scenario is scripted inside the app.
#
#   pwsh prototypes/native-eval/measure.ps1 -Candidate gpui
#
param(
    [Parameter(Mandatory)][ValidateSet('gpui', 'gpui-fast', 'nsh')][string]$Candidate,
    [int]$Runs = 3,
    [string]$Out
)

$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$exe = @{
    'gpui'      = "$here\gpui\target\release\verre-eval-gpui.exe"
    'gpui-fast' = "$here\gpui\target-fast\release\verre-eval-gpui.exe"
    'nsh'       = "$here\nsh\target\release\verre-eval-nsh.exe"
}[$Candidate]
if (-not (Test-Path $exe)) { throw "Build first: $exe is missing" }
if (-not $Out) {
    $results = Join-Path (Resolve-Path "$here\..\..") 'bench\results'
    $Out = Join-Path $results ("{0}-native-{1}.json" -f (Get-Date -Format 'yyyyMMdd-HHmmss'), $Candidate)
}

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text;
public class Probe {
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int s);
    [DllImport("kernel32.dll")] static extern IntPtr OpenThread(uint access, bool inherit, uint id);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll")] static extern int GetThreadDescription(IntPtr h, out IntPtr name);
    [DllImport("ntdll.dll")] static extern int NtQueryInformationThread(IntPtr h, int cls, out IntPtr value, int size, IntPtr returned);
    // The module holding the thread's Win32 start address.
    public static string StartModule(int pid, uint id) {
        var h = OpenThread(0x0040, false, id);
        if (h == IntPtr.Zero) return "";
        IntPtr start; int status = NtQueryInformationThread(h, 9, out start, IntPtr.Size, IntPtr.Zero);
        CloseHandle(h);
        if (status != 0) return "";
        foreach (System.Diagnostics.ProcessModule m in System.Diagnostics.Process.GetProcessById(pid).Modules) {
            long at = start.ToInt64(), from = m.BaseAddress.ToInt64();
            if (at >= from && at < from + m.ModuleMemorySize) return m.ModuleName;
        }
        return "";
    }
    public static IntPtr Window(uint target) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            uint pid; GetWindowThreadProcessId(h, out pid);
            if (pid == target && IsWindowVisible(h)) {
                var t = new StringBuilder(128); GetWindowText(h, t, 128);
                if (t.ToString().StartsWith("Verre")) { found = h; return false; }
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }
    public static bool Cloaked(IntPtr h) { int v; DwmGetWindowAttribute(h, 14, out v, 4); return v != 0; }
    public static string ThreadName(uint id) {
        var h = OpenThread(0x0800, false, id);
        if (h == IntPtr.Zero) return "";
        IntPtr p; var name = "";
        if (GetThreadDescription(h, out p) >= 0 && p != IntPtr.Zero) name = Marshal.PtrToStringUni(p);
        CloseHandle(h);
        return name;
    }
}
"@

function Start-App([string]$Arguments) {
    $info = [Diagnostics.ProcessStartInfo]::new($exe, $Arguments)
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $process = [Diagnostics.Process]::Start($info)
    $process.BeginErrorReadLine()
    @{ Process = $process; Events = @{}; Pending = $null }
}

# Reads EVENT lines until one named $Name arrives.
function Wait-Event($App, [string]$Name, [int]$Seconds) {
    $deadline = [DateTime]::UtcNow.AddSeconds($Seconds)
    while (-not $App.Events.ContainsKey($Name)) {
        if (-not $App.Pending) { $App.Pending = $App.Process.StandardOutput.ReadLineAsync() }
        $left = [int]($deadline - [DateTime]::UtcNow).TotalMilliseconds
        if ($left -le 0 -or -not $App.Pending.Wait($left)) { throw "timed out waiting for $Name" }
        $line = $App.Pending.Result
        $App.Pending = $null
        if ($null -eq $line) { throw "app exited before $Name" }
        if ($line -match '^EVENT (\S+) (.*)$') { $App.Events[$Matches[1]] = $Matches[2] | ConvertFrom-Json }
    }
    $App.Events[$Name]
}

function Stop-App($App) {
    if (-not $App.Process.HasExited) { $App.Process.Kill() }
    $App.Process.WaitForExit()
}

function Get-Memory([int]$Id) {
    $perf = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess=$Id"
    $process = Get-Process -Id $Id
    [ordered]@{
        privateWorkingSetMB = [math]::Round($perf.WorkingSetPrivate / 1MB, 1)
        privateBytesMB      = [math]::Round($process.PrivateMemorySize64 / 1MB, 1)
        workingSetMB        = [math]::Round($process.WorkingSet64 / 1MB, 1)
        threads             = $process.Threads.Count
        handles             = $process.HandleCount
    }
}

function Get-Activity([int]$Id) {
    # The CPU time and its clock are read together; the slower thread counters
    # carry their own timestamp.
    $cpu = (Get-Process -Id $Id).TotalProcessorTime.TotalMilliseconds
    $at = [Diagnostics.Stopwatch]::GetTimestamp()
    $threads = @{}
    foreach ($t in Get-CimInstance Win32_PerfRawData_PerfProc_Thread -Filter "IDProcess=$Id") {
        $threads[[int]$t.IDThread] = @([double]$t.ContextSwitchesPersec, [double]$t.Timestamp_Sys100NS)
    }
    @{ Cpu = $cpu; At = $at; Threads = $threads }
}

function Compare-Activity([int]$Id, $Before, $After) {
    $seconds = ($After.At - $Before.At) / [Diagnostics.Stopwatch]::Frequency
    $perThread = foreach ($thread in $After.Threads.Keys) {
        if ($Before.Threads.ContainsKey($thread)) {
            $a = $Before.Threads[$thread]
            $b = $After.Threads[$thread]
            [pscustomobject]@{
                name   = [Probe]::ThreadName($thread)
                module = [Probe]::StartModule($Id, $thread)
                perSec = [math]::Round(($b[0] - $a[0]) / (($b[1] - $a[1]) / 1e7), 1)
            }
        }
    }
    [ordered]@{
        seconds            = [math]::Round($seconds, 1)
        cpuMs              = [math]::Round($After.Cpu - $Before.Cpu, 1)
        cpuPercentOfCore   = [math]::Round(($After.Cpu - $Before.Cpu) / ($seconds * 10), 3)
        contextSwitchesSec = [math]::Round(($perThread | Measure-Object perSec -Sum).Sum, 1)
        busiestThreads     = @($perThread | Sort-Object perSec -Descending | Select-Object -First 5)
    }
}

# What a screen reader can reach, as UI Automation reports it.
function Get-Accessibility([IntPtr]$Window) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($Window)
    $all = [System.Windows.Automation.Condition]::TrueCondition
    $null = $root.FindAll('Subtree', $all)
    Start-Sleep -Seconds 2
    $elements = @($root.FindAll('Subtree', $all))
    $texts = [Text.StringBuilder]::new()
    $edits = @()
    foreach ($e in $elements) {
        $type = $e.Current.ControlType.ProgrammaticName -replace 'ControlType\.', ''
        $null = $texts.AppendLine($e.Current.Name)
        $pattern = $null
        if ($e.TryGetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern, [ref]$pattern)) {
            $null = $texts.AppendLine($pattern.DocumentRange.GetText(-1))
        }
        if ($type -eq 'Edit') { $edits += $e.Current.Name }
    }
    $seen = $texts.ToString()
    $types = [ordered]@{}
    $elements | Group-Object { $_.Current.ControlType.ProgrammaticName -replace 'ControlType\.', '' } |
        Sort-Object Name | ForEach-Object { $types[$_.Name] = $_.Count }
    [ordered]@{
        elements          = $elements.Count
        controlTypes      = $types
        messageText       = $seen.Contains('(m0901)')
        codeText          = $seen.Contains('def percentile')
        mathSource        = $seen.Contains('\int_0^1')
        headingText       = $seen.Contains('Performance notes')
        roleLabel         = $seen -match '(?m)^Assistant\r?$'
        composerNames     = $edits
        namedTextElements = @($elements | Where-Object { $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Text -and $_.Current.Name }).Count
    }
}

function Get-Median($Values) {
    $sorted = @($Values | Where-Object { $null -ne $_ } | Sort-Object)
    if ($sorted.Count -eq 0) { return $null }
    $sorted[[math]::Floor(($sorted.Count - 1) / 2)]
}

# The median of every numeric leaf across the runs.
function Merge-Medians($Objects) {
    $first = @($Objects)[0]
    if ($first -is [System.Collections.IDictionary] -or $first -is [pscustomobject]) {
        $keys = if ($first -is [System.Collections.IDictionary]) { $first.Keys } else { $first.PSObject.Properties.Name }
        $merged = [ordered]@{}
        foreach ($key in $keys) {
            if ($key -in 'monitorLines', 'slowFrames', 'busiestThreads', 'accessibility') { continue }
            $values = @($Objects | ForEach-Object { $_.$key })
            $merged[$key] = Merge-Medians $values
        }
        return $merged
    }
    if ($first -is [int] -or $first -is [long] -or $first -is [double] -or $first -is [decimal]) {
        return Get-Median $Objects
    }
    $first
}

$lzma = Join-Path $env:TEMP "eval-$Candidate.exe"
Copy-Item $exe $lzma -Force
Remove-Item "$lzma.lzma" -ErrorAction SilentlyContinue
& 'C:\Program Files\Git\mingw64\bin\xz.exe' --format=lzma -9 $lzma
$size = [ordered]@{ exeBytes = (Get-Item $exe).Length; lzmaBytes = (Get-Item "$lzma.lzma").Length }
Remove-Item "$lzma.lzma"

# A first launch pays for the antivirus scan of a new executable.
$warm = Start-App '--hold 1'
$null = Wait-Event $warm 'settled' 120
Stop-App $warm

$scenarios = [ordered]@{}
$scenarios.idle = @(for ($run = 1; $run -le $Runs; $run++) {
        $app = Start-App '--hold 90'
        $first = Wait-Event $app 'first_frame' 60
        $content = Wait-Event $app 'first_content' 60
        Start-Sleep -Seconds 15
        $window = [Probe]::Window($app.Process.Id)
        $memory = Get-Memory $app.Process.Id
        $before = Get-Activity $app.Process.Id
        Start-Sleep -Seconds 30
        $idle = Compare-Activity $app.Process.Id $before (Get-Activity $app.Process.Id)
        $result = [ordered]@{
            firstFrameMs   = $first.ms
            firstContentMs = $content.ms
            windowVisible  = $window -ne [IntPtr]::Zero -and -not [Probe]::Cloaked($window)
            after15s       = $memory
            idle30s        = $idle
        }
        if ($run -eq 1) {
            # Input method modules inside the process (they count in its memory).
            $result.imeModules = @((Get-Process -Id $app.Process.Id).Modules |
                    Where-Object { $_.FileName -match 'metasequoia|msime|ime\\' } |
                    ForEach-Object { $_.ModuleName })
        }
        Stop-App $app
        $result
        Write-Host "idle $run done"
    })

# Memory without the composer, to see what the text field costs.
$scenarios.idleNoComposer = @(for ($run = 1; $run -le $Runs; $run++) {
        $app = Start-App '--no-composer --hold 60'
        $null = Wait-Event $app 'first_content' 60
        Start-Sleep -Seconds 15
        [ordered]@{ after15s = Get-Memory $app.Process.Id }
        Stop-App $app
    })

# Accessibility of a screen with headings, math, code and the composer.
$app = Start-App '--at 901 --hold 30'
$null = Wait-Event $app 'settled' 60
Start-Sleep -Seconds 1
$accessibility = Get-Accessibility ([Probe]::Window($app.Process.Id))
Stop-App $app

$work = [ordered]@{ stream = '--scenario stream --hold 30'; scroll = '--scenario scroll --hold 30'; big = '--scenario big --hold 30' }
if ($Candidate -ne 'nsh') { $work.bigChunked = '--scenario big --chunk --hold 30' }
foreach ($name in $work.Keys) {
    $event = if ($name -eq 'stream') { 'stream' } else { 'scroll' }
    $scenarios[$name] = @(for ($run = 1; $run -le $Runs; $run++) {
            $app = Start-App $work[$name]
            $first = Wait-Event $app 'first_frame' 60
            $content = Wait-Event $app 'first_content' 60
            $metrics = Wait-Event $app $event 900
            $null = Wait-Event $app 'settled' 60
            Start-Sleep -Seconds 2
            $memory = Get-Memory $app.Process.Id
            Stop-App $app
            if ($run -gt 1 -and $metrics.monitorLines) { $metrics.PSObject.Properties.Remove('monitorLines') }
            [ordered]@{ firstFrameMs = $first.ms; firstContentMs = $content.ms; metrics = $metrics; after = $memory }
            Write-Host "$name $run done"
        })
}

$app = Start-App '--scenario select --hold 5'
$selection = Wait-Event $app 'select' 900
Stop-App $app
# A short range with a table and display math, all within one viewport.
$app = Start-App '--scenario select --from 1151 --to 1154 --hold 5'
$shortSelection = Wait-Event $app 'select' 900
Stop-App $app

$medians = [ordered]@{}
foreach ($name in $scenarios.Keys) { $medians[$name] = Merge-Medians $scenarios[$name] }

$cpu = Get-CimInstance Win32_Processor
$os = Get-CimInstance Win32_OperatingSystem
[ordered]@{
    candidate     = $Candidate
    date          = (Get-Date).ToString('o')
    machine       = [ordered]@{
        cpu     = $cpu.Name.Trim()
        gpus    = @(Get-CimInstance Win32_VideoController | ForEach-Object { "$($_.Name) $($_.DriverVersion)" })
        os      = "$($os.Caption) $($os.BuildNumber)"
        display = 'primary 1920x1080 at 300 Hz (DwmFlush period 3.9 ms)'
        rustc   = (& "$env:USERPROFILE\.cargo\bin\rustc.exe" --version)
    }
    runs          = $Runs
    size          = $size
    medians       = $medians
    accessibility = $accessibility
    selection     = $selection
    selectionShort = $shortSelection
    raw           = $scenarios
} | ConvertTo-Json -Depth 12 | Set-Content -Path $Out -Encoding utf8NoBOM
Write-Host "wrote $Out"

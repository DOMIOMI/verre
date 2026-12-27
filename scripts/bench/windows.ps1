# Windows implementation of the process probes used by bench.ps1. A Linux or macOS port provides
# the same functions: New-BenchGroup, Start-InBenchGroup, Stop-BenchGroup, Get-BenchDescendants,
# Get-BenchSample, Get-BenchThreadNames, Get-BenchMemoryMap and Get-BenchMachine.

if (-not ('VerreBench.Native' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;

namespace VerreBench {
  public static class Native {
    [StructLayout(LayoutKind.Sequential)]
    struct BasicLimits {
      public long PerProcessUserTimeLimit, PerJobUserTimeLimit;
      public uint LimitFlags;
      public UIntPtr MinimumWorkingSetSize, MaximumWorkingSetSize;
      public uint ActiveProcessLimit;
      public UIntPtr Affinity;
      public uint PriorityClass, SchedulingClass;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct IoCounters { public ulong A, B, C, D, E, F; }
    [StructLayout(LayoutKind.Sequential)]
    struct ExtendedLimits {
      public BasicLimits Basic;
      public IoCounters Io;
      public UIntPtr ProcessMemoryLimit, JobMemoryLimit, PeakProcessMemoryUsed, PeakJobMemoryUsed;
    }
    [StructLayout(LayoutKind.Sequential)]
    public struct MemoryInfo {
      public IntPtr BaseAddress, AllocationBase;
      public uint AllocationProtect;
      public ushort PartitionId;
      public UIntPtr RegionSize;
      public uint State, Protect, Type;
    }

    [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr CreateJobObjectW(IntPtr a, IntPtr name);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetInformationJobObject(IntPtr job, int cls, ref ExtendedLimits info, int len);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
    [DllImport("kernel32.dll", SetLastError = true)] public static extern bool TerminateJobObject(IntPtr job, uint code);
    [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr OpenThread(uint access, bool inherit, uint id);
    [DllImport("kernel32.dll")] static extern int GetThreadDescription(IntPtr thread, out IntPtr description);
    [DllImport("kernel32.dll")] static extern IntPtr LocalFree(IntPtr memory);
    [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr OpenProcess(uint access, bool inherit, int id);
    [DllImport("kernel32.dll")] static extern UIntPtr VirtualQueryEx(IntPtr process, IntPtr address, out MemoryInfo info, UIntPtr length);
    [DllImport("ntdll.dll")] static extern int NtQuerySystemInformation(int cls, IntPtr buffer, int length, out int needed);

    // The private working set, then an id and a context switch count for every thread, from
    // SystemProcessInformation (64-bit layout). The thread performance counters give the same
    // but take seconds to read.
    public static long[] ProcessCounters(int pid) {
      int length = 1 << 20;
      while (true) {
        IntPtr buffer = Marshal.AllocHGlobal(length);
        try {
          int needed;
          int status = NtQuerySystemInformation(5, buffer, length, out needed);
          if (status == unchecked((int)0xC0000004)) { length = needed + (1 << 16); continue; }
          if (status < 0) throw new InvalidOperationException("NtQuerySystemInformation failed");
          IntPtr entry = buffer;
          while (true) {
            if (Marshal.ReadIntPtr(entry, 80).ToInt64() == pid) {
              int threads = Marshal.ReadInt32(entry, 4);
              var values = new long[1 + 2 * threads];
              values[0] = Marshal.ReadInt64(entry, 8);
              for (int i = 0; i < threads; i++) {
                int thread = 256 + 80 * i;
                values[1 + 2 * i] = Marshal.ReadIntPtr(entry, thread + 48).ToInt64();
                values[2 + 2 * i] = (uint)Marshal.ReadInt32(entry, thread + 64);
              }
              return values;
            }
            int next = Marshal.ReadInt32(entry, 0);
            if (next == 0) throw new InvalidOperationException("No such process");
            entry += next;
          }
        } finally { Marshal.FreeHGlobal(buffer); }
      }
    }

    public static IntPtr CreateKillOnCloseJob() {
      IntPtr job = CreateJobObjectW(IntPtr.Zero, IntPtr.Zero);
      if (job == IntPtr.Zero) throw new InvalidOperationException("CreateJobObject failed");
      var limits = new ExtendedLimits();
      limits.Basic.LimitFlags = 0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
      if (!SetInformationJobObject(job, 9, ref limits, Marshal.SizeOf(typeof(ExtendedLimits))))
        throw new InvalidOperationException("SetInformationJobObject failed");
      return job;
    }

    public static Dictionary<long, string> ThreadNames(int pid) {
      var names = new Dictionary<long, string>();
      foreach (ProcessThread thread in Process.GetProcessById(pid).Threads) {
        string name = "(unnamed)";
        IntPtr handle = OpenThread(0x0800 /* THREAD_QUERY_LIMITED_INFORMATION */, false, (uint)thread.Id);
        if (handle != IntPtr.Zero) {
          IntPtr text;
          if (GetThreadDescription(handle, out text) >= 0) {
            var value = Marshal.PtrToStringUni(text);
            if (!string.IsNullOrEmpty(value)) name = value;
            LocalFree(text);
          }
          CloseHandle(handle);
        }
        names[thread.Id] = name;
      }
      return names;
    }

    // Committed bytes by kind. An allocation holding a guard page is a thread stack; other private
    // memory is heaps and direct allocations.
    public static Dictionary<string, long> MemoryMap(int pid) {
      IntPtr process = OpenProcess(0x0400 /* PROCESS_QUERY_INFORMATION */, false, pid);
      if (process == IntPtr.Zero) throw new InvalidOperationException("OpenProcess failed");
      try {
        var regions = new List<MemoryInfo>();
        var stacks = new HashSet<long>();
        long address = 0;
        MemoryInfo info;
        while (address < 0x7FFFFFFF0000L &&
               VirtualQueryEx(process, new IntPtr(address), out info, (UIntPtr)Marshal.SizeOf(typeof(MemoryInfo))) != UIntPtr.Zero) {
          if (info.State == 0x1000 /* MEM_COMMIT */) {
            regions.Add(info);
            if ((info.Protect & 0x100 /* PAGE_GUARD */) != 0) stacks.Add(info.AllocationBase.ToInt64());
          }
          address = info.BaseAddress.ToInt64() + (long)info.RegionSize.ToUInt64();
        }
        var totals = new Dictionary<string, long> {
          { "stackCommit", 0 }, { "privateOtherCommit", 0 }, { "mappedCommit", 0 }, { "imageCommit", 0 }
        };
        foreach (var region in regions) {
          string kind = region.Type == 0x1000000 ? "imageCommit"
            : region.Type == 0x40000 ? "mappedCommit"
            : stacks.Contains(region.AllocationBase.ToInt64()) ? "stackCommit" : "privateOtherCommit";
          totals[kind] += (long)region.RegionSize.ToUInt64();
        }
        return totals;
      } finally { CloseHandle(process); }
    }
  }
}
'@
}

function New-BenchGroup { [VerreBench.Native]::CreateKillOnCloseJob() }

# Starts the program with extra environment variables and without the ones named in $Remove.
# Membership of the group is inherited, so agents the program starts belong to it too.
function Start-InBenchGroup {
    param($Group, [string]$Exe, [string[]]$Arguments, [hashtable]$Environment, [string[]]$Remove, [string]$LogDir)
    $set = @{} + $Environment
    foreach ($name in $Remove) { $set[$name] = $null }
    $start = @{
        FilePath               = $Exe
        PassThru               = $true
        Environment            = $set
        RedirectStandardOutput = Join-Path $LogDir 'stdout.txt'
        RedirectStandardError  = Join-Path $LogDir 'stderr.txt'
        WorkingDirectory       = $LogDir
    }
    if ($Arguments) { $start.ArgumentList = $Arguments }
    # A console program would otherwise open a window.
    if ([IO.Path]::GetFileNameWithoutExtension($Exe) -notlike 'verre-desktop*') { $start.WindowStyle = 'Hidden' }
    $process = Start-Process @start
    if (-not [VerreBench.Native]::AssignProcessToJobObject($Group, $process.Handle)) {
        $process.Kill($true)
        throw 'Could not put the process into the benchmark job'
    }
    $process
}

function Get-BenchDescendants {
    param([int]$ProcessId)
    $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Name, CreationDate
    $root = $all | Where-Object ProcessId -EQ $ProcessId
    if (-not $root) { return @() }
    $found = [System.Collections.Generic.List[object]]::new()
    $queue = [System.Collections.Generic.Queue[object]]::new()
    $queue.Enqueue($root)
    while ($queue.Count) {
        $parent = $queue.Dequeue()
        # A process id can be reused, so a child must also be newer than its parent.
        foreach ($child in $all) {
            if ($child.ParentProcessId -eq $parent.ProcessId -and $child.CreationDate -ge $parent.CreationDate) {
                $found.Add($child)
                $queue.Enqueue($child)
            }
        }
    }
    $found
}

# Terminates everything in the group and returns the names of processes that outlived it.
function Stop-BenchGroup {
    param($Group, [int]$ProcessId)
    $members = @(Get-BenchDescendants $ProcessId) + @(Get-CimInstance Win32_Process -Filter "ProcessId=$ProcessId")
    [void][VerreBench.Native]::TerminateJobObject($Group, 1)
    [void][VerreBench.Native]::CloseHandle($Group)
    $deadline = (Get-Date).AddSeconds(15)
    do {
        Start-Sleep -Milliseconds 300
        $alive = @($members | Where-Object {
                $now = Get-CimInstance Win32_Process -Filter "ProcessId=$($_.ProcessId)"
                $now -and $now.CreationDate -eq $_.CreationDate
            })
    } while ($alive.Count -and (Get-Date) -lt $deadline)
    @($alive | ForEach-Object Name)
}

function Get-BenchSample {
    param([int]$ProcessId, [switch]$Cheap)
    $process = Get-Process -Id $ProcessId -ErrorAction Stop
    $io = Get-CimInstance Win32_Process -Filter "ProcessId=$ProcessId" -Property ReadTransferCount, WriteTransferCount
    $sample = [ordered]@{
        at         = (Get-Date).ToUniversalTime().ToString('o')
        cpuSeconds = [math]::Round($process.TotalProcessorTime.TotalSeconds, 3)
        readBytes  = [int64]$io.ReadTransferCount
        writeBytes = [int64]$io.WriteTransferCount
    }
    if ($Cheap) { return $sample }
    $counters = [VerreBench.Native]::ProcessCounters($ProcessId)
    $children = @(Get-BenchDescendants $ProcessId | ForEach-Object {
            $child = Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue
            if ($child) {
                [ordered]@{ name = $_.Name; threads = $child.Threads.Count; privateBytes = $child.PrivateMemorySize64 }
            }
        })
    $sample.threads = $process.Threads.Count
    $sample.privateBytes = $process.PrivateMemorySize64
    $sample.privateWorkingSet = $counters[0]
    $sample.workingSet = $process.WorkingSet64
    $sample.handles = $process.HandleCount
    $sample.threadSwitches = @{}
    for ($i = 1; $i -lt $counters.Count; $i += 2) { $sample.threadSwitches[$counters[$i]] = $counters[$i + 1] }
    $sample.contextSwitches = [int64]($sample.threadSwitches.Values | Measure-Object -Sum).Sum
    $sample.children = $children
    $sample
}

# Thread id to the name the program gave it.
function Get-BenchThreadNames { param([int]$ProcessId) [VerreBench.Native]::ThreadNames($ProcessId) }

function Get-BenchMemoryMap { param([int]$ProcessId) [VerreBench.Native]::MemoryMap($ProcessId) }

function Get-BenchMachine {
    $cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
    [ordered]@{
        os                = [System.Runtime.InteropServices.RuntimeInformation]::OSDescription
        cpu               = $cpu.Name.Trim()
        cores             = [int]$cpu.NumberOfCores
        logicalProcessors = [Environment]::ProcessorCount
        ramBytes          = [int64](Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory
    }
}

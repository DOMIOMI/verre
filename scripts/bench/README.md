# Idle resource benchmark

Measures what a Verre core costs while nobody uses it: threads, private bytes, private working set,
handles, CPU time, context switches and child processes. It needs PowerShell 7.4 or later. Only
Windows probes exist (`windows.ps1`); another platform adds the same functions in its own file.

```powershell
cargo build --release -p verre-cli --features claude,codex,acp,antigravity-store
./scripts/bench/bench.ps1 -Exe target/release/verre.exe -Commit (git rev-parse --short HEAD) -Label branch
```

`-Exe` takes `verre` (run as `verre serve`) or `verre-desktop` (run with `--new-instance`, so it
never reaches a Verre already open; a window appears). Results go to `bench/results/`.

## What it does

The core gets an empty temporary `VERRE_HOME` and indexes the agent histories on this machine,
read-only, which is the workload of a real installation. It and everything it starts run in a job
that is terminated at the end, and the temporary folder is removed.

| Phase | What is measured |
|---|---|
| `cold` | A first start, after indexing finished. |
| `warm` | A restart on the same data folder. |
| `connected` | A client that reports it is on screen, lists all threads, opens the largest Claude Code or Codex transcript and pages through it. |
| `closed` | From `-ClosedWaitSeconds` (150) after that client closed the thread and disconnected, for the idle window. |

`connected` and `closed` run with `-Phases ... client`. A visible client makes the core ask
protocol-only agents (Kiro, Devin, other ACP agents) for their sessions, as the app does, which
starts them. No message is ever sent to an agent.

Indexing counts as finished once, for 30 seconds in a row, the process used less than half a CPU
second per 5 seconds and neither the index nor the log changed. Each phase then takes `-Samples`
(5) samples spread over `-IdleSeconds` (120) and reports their medians, the CPU time and context
switches over that window, switches by thread name, and the committed memory by kind.

The full first indexing can take many minutes. To compare builds on the warm and client phases,
index once and reuse the result:

```powershell
./scripts/bench/bench.ps1 -Exe old.exe -Phases cold -SaveHome $env:TEMP/seed
./scripts/bench/bench.ps1 -Exe new.exe -Phases warm,client -SeedHome $env:TEMP/seed
```

The seed folder holds a full-text index of your conversations. Delete it afterwards.

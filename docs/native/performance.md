# Performance of the native app and the WebView shell

Measured on Windows only, with `scripts/bench/gui.ps1` (see [scripts/bench](../../scripts/bench/README.md)).

| Build | What it is |
|---|---|
| v0.8.9 | The released WebView shell (the installed `verre-desktop.exe`, copied aside) |
| branch WebView | The same shell built from this branch (`cargo build --release -p verre-desktop --features tauri/custom-protocol`) |
| native | `cargo build --profile native -p verre-native` from this branch, `opt-level = "s"`, with the changes below |

## Machine

AMD Ryzen 9 9955HX (16 cores, 32 threads), 32 GB RAM, NVIDIA GeForce RTX 5070 Ti Laptop (driver
32.0.16.1742), Windows 11 (10.0.26300), WebView2 159.0.4402.78, "balanced" power plan. The window
is 1280×820 at 100 % scaling on a 1920×1080, 300 Hz monitor. The installed Verre was running during
the measurements, and the machine was not reserved for them. A wallpaper slideshow with automatic
accent colour changed the system colours once a minute.

## Results

Medians, with the range where it matters. MB is 2^20 bytes. Memory, CPU and wakeups are summed over
the app's process tree (WebView2 included, no agent processes). The native app's scrolling rows were
measured again after [smooth wheel scrolling and the repaint fix](#changes-made-after-measuring); the
other rows are from the first run.

| | v0.8.9 | branch WebView | native |
|---|---|---|---|
| **Size** | | | |
| exe, MB | 17.8 | 18.5 | 75.9 |
| installer, MB | 6.1 | 6.2 | 20.0 |
| **Start** (10 runs) | | | |
| window shown, ms | 575 (554–609) | 603 (557–632) | 313 (297–348) |
| content visible, ms | 1,033 (982–1,069) | 1,055 (1,026–1,103) | 549 (510–573) |
| **Open the long conversation** (3 runs) | | | |
| content visible, ms | 583 (277–800) | 800 (783–807) | 126 (120–131) |
| CPU, s | 1.20 | 1.30 | 0.64 |
| **Private working set, MB** (3 runs) | | | |
| start page | 190 | 174 | 27 |
| conversation open | 221 | 207 | 78 |
| after scrolling | 381 (291–385) | 363 | 98 |
| after 5 minutes idle | 382 (288–387) | 365 | 98 |
| **Committed private bytes, MB** | | | |
| start page | 328 | 307 | 86 |
| conversation open | 367 | 348 | 137 |
| after scrolling | 517 | 497 | 160 |
| after 5 minutes idle | 485 | 463 | 160 |
| **Dedicated GPU memory, MB** | | | |
| start page / open / scrolled / 5 min idle | 69 / 71 / 64 / 32 | 71 / 70 / 64 / 31 | 35 / 36 / 36 / 36 |
| processes / threads at start | 7 / 342 | 7 / 284 | 1 / 121 |
| **Idle** | | | |
| start page: CPU, % of one core | 1.75 | 1.57 | 0.25 |
| start page: wakeups (context switches) per s | 330 | 148 | 87 |
| 5th minute after use: CPU, % of one core | 2.95 | 2.74 | 2.13 |
| 5th minute after use: wakeups per s | 767 | 502 | 146 |
| **Scrolling** (300 notches in 4.8 s, up then down) | | | |
| frames drawn, up / down | 878 / 892 | 870 / 900 | 1,114 / 1,164 |
| gap between frames p50 / p95, ms | 3.3 / 10 | 3.3 / 10 | 3.3 / 6.7 |
| longest gap scrolling up, ms | 47 (40–47) | 43 (43–47) | 13 (10–60) |
| CPU up / down, s | 8.4 / 7.9 | 8.3 / 7.7 | 3.9 / 3.9 |
| **Typing** (35 keys × 3 runs) | | | |
| key to composed frame, ms, median (max) | 14.5 (64) | 14.5 (35) | 13.7 (26) |

Raw results, with every sample and every process:
[`20261228-173151-gui-main.json`](../../bench/results/20261228-173151-gui-main.json) and
[`20261228-184031-gui-opt-level.json`](../../bench/results/20261228-184031-gui-opt-level.json).

## `opt-level` 3 against `"s"`

Five interleaved runs each, native app.

| | `s` | `3` |
|---|---|---|
| exe, MB | 75.9 | 109.5 |
| open, ms | 129 | 129 |
| scroll CPU up / down, s | 2.52 / 2.48 | 2.17 / 2.31 |
| typing, ms | 13.7 | 13.5 |
| conversation open / after scrolling, MB | 78 / 98 | 77 / 98 |

`3` saves about 10 % of scroll CPU (the ranges overlap going down) and nothing a reader would
notice, for 44 % more exe. `"s"` stays. Cold start was not compared.

## Conclusions

- The native app starts about twice as fast, opens the long conversation 4 to 6 times faster, and
  holds a quarter to a seventh of the private working set, in one process instead of seven.
- Idle, it costs less CPU and fewer wakeups. All three builds cost more after use than on the start
  page.
- Typing latency is the same for practical purposes.
- The exe and installer are 3 to 4 times larger. The WebView shell borrows the system's WebView2,
  which these sizes and no others here leave out.
- Wheel scrolling is animated like the WebView's and costs less than half the CPU.

## Changes made after measuring

**Wheel distance.** The native app scrolled 60 px per wheel notch against the WebView's 100 px:
gpui's list takes a wheel line as 20 px, Chromium as 33.3 px.

**Smooth wheel.** The native app also drew one frame per notch, so each notch jumped 100 px.
`apps/native/src/ui/wheel.rs` now eases it with Chromium's curve: 200 ms for one notch, retargeted
when more arrive, none when Windows has animations off. Touchpad pixels apply at once. Traced frame
by frame, one notch moves 100 px over 180 ms in v0.8.9 and 170 ms in the native app, and five notches
100 ms apart move 500 px over 580 and 573 ms. The trace used a temporary addition to the probe.
Scrolling up, the native CPU rose from 2.3 to 3.9 s because it now draws 1,114 frames, not 300.

**Stalls.** 4 of 45 upward scrolls had had a gap of 150 to 277 ms. Older history, Markdown and
highlighting were not the cause: sampled stacks showed the UI thread idle. Every stall traced fell
on the slideshow's colour change (`WM_DWMCOLORIZATIONCOLORCHANGED`, `ImmersiveColorSet`), when Windows
holds back `WM_PAINT` for about 250 ms, and gpui draws only from that message. For 400 ms after a
change, `apps/native/src/desktop/repaint.rs` now sends the window a paint per frame. The longest gap
in three scrolls timed across a change:

| | before | after | v0.8.9 |
|---|---|---|---|
| longest gap, ms | 247, 203, 253 | 57, 70, 90 | 50, 43, 43 |

What remains is time the UI thread spends in Windows' own handling of the change; the WebView
composes on another thread. 30 further upward scrolls had no gap over 20 ms.

The later run, with every sample, is
[`20261228-213619-gui-smooth-scroll.json`](../../bench/results/20261228-213619-gui-smooth-scroll.json).
Its native build held the same memory as before (27 / 78 / 98 MB at start, open and after
scrolling), used 0.15 % of a core idle with 89 wakeups a second, and has one thread more (122). Its
exe was 72.3 MB; the difference from 75.9 MB was not looked into.
## Without a usable GPU

A virtual machine, a disabled or broken driver and most remote desktop sessions leave Windows with
WARP, its CPU rasterizer. The native app needs no code of its own for this. `gpui-fast-d3d11` takes
the first DXGI adapter that gives a Direct3D 10.1 device, and the Microsoft Basic Render Driver
(WARP) is such an adapter, listed last. On a software adapter gpui-fast also redraws only what
changed and skips hidden rectangles.

Measured on the machine above with the app forced onto WARP. A temporary patch of the renderer
crate, not committed, skipped hardware adapters when the exe name ended in `-warp`, so both columns
ran one binary. `d3d10warp.dll` was loaded and dedicated GPU memory was zero. The third column also
restricts the benchmark and the app to 4 logical processors (affinity `0x55`), as a smaller
machine would.

| | hardware | WARP | WARP, 4 logical CPUs |
|---|---|---|---|
| window shown / content visible, ms (8 runs) | 252 / 490 | 126 / 354 | not measured |
| open the long conversation, ms | 125 | 163 | 161 |
| CPU to open it, s | 0.69 | 2.27 | 1.44 |
| private working set at start / open / scrolled, MB | 27 / 78 / 98 | 37 / 113 / 144 | 37 / 112 / 143 |
| threads at start | 122 | 46 | 22 |
| idle start page, CPU % of one core | 0.25 | 0.10 | 0.00 |
| idle 30 to 90 s after typing, CPU % of one core | 1.77 | 3.87 | not measured |
| frames for 300 wheel notches, up / down | 1,140 / 1,166 | 791 / 841 | 746 / 758 |
| gap between frames p50 / p95, ms | 3.3 / 6.7 | 6.7 / 10 | 6.7 / 10 |
| longest gap scrolling up, ms | 13 (10–73) | 13 (13–73) | 15 (13–17) |
| scroll CPU up / down, s | 3.9 / 4.0 | 19.3 / 17.8 | 11.3 / 10.9 |
| key to composed frame, ms | 14.3 | 16.7 | 16.6 |

Medians of 3 session runs, 2 in the third column. Scrolling is where WARP costs: about four cores
of this CPU for the 4.8 seconds of wheel input, and about 2.3 when held to four logical processors.
It starts faster because no vendor driver is loaded. In each configuration one session attempt drew
only about 142 of the scroll frames and was repeated. Raw results:
[`20261228-223051-gui-software-rendering.json`](../../bench/results/20261228-223051-gui-software-rendering.json)
and [`20261228-225641-gui-warp-4cpu.json`](../../bench/results/20261228-225641-gui-warp-4cpu.json).

Text, code, tables, formulas, Mermaid diagrams and the turn rail were checked in screen captures on
WARP. Not measured: a real remote desktop session or virtual machine, an older CPU, or a window
larger than 1280×820 (WARP's cost grows with the pixels drawn).

**Device loss.** After a driver reset or update the frame thread sees
`GetDeviceRemovedReason` fail, makes new devices 350 ms later (5 attempts) and has each window
rebuild its renderer. A window that fails 5 rebuilds in a row, or a machine where no new device can
be made, panics with "Device lost", which in the packaged build ends the app. The recovery was
exercised three times in a row by a temporary patch that asked for new devices without a real
reset: the app kept running and drew the conversation, diagrams included. A real reset was not
forced, so its detection is checked by reading the code only.

## Method

- **Isolation.** Every home the app could read points into a temporary folder, `PATH` is narrowed,
  every built-in agent but Claude Code is disabled, and Claude Code's binary path names a file that
  does not exist. Narrowing `PATH` alone is not enough: Verre also searches the `PATH` saved in the
  registry.
- **History.** `gen-history.mjs` writes one Claude Code transcript of 500 turns (4,501 rows, 4.4 MB:
  Markdown, Rust code, tables, Read, Edit and Bash calls). All builds read the same file. It names
  the repository folder as its project, which the app only reads.
- **State.** Each build starts once to index the history and fill its caches. Every measured run
  starts from a copy of that data folder. Runs of the builds are interleaved.
- **Observation from outside.** `scripts/bench/probe` receives every frame DWM composes for the
  window (Windows.Graphics.Capture) and posts mouse and key messages to it. No build has a test
  hook, and the three are driven alike.
- **Content visible** is the first captured frame that differs from a settled screenshot of the same
  build in at most 0.5 % of pixels, counted from process launch or from the click.
- **Memory** is read 15 s after the start page settles, 10 s after the conversation opens, 10 s after
  scrolling, and in the 5th minute after typing. CPU and wakeups come from 30 s on the start page and
  60 s in the 5th minute, with the draft in the composer.
- The window is kept on top and the real cursor is moved onto it, because hover controls need it.
  A run that lost its input is repeated; none was.

## Not measured, or not comparable

- A cold boot. "Start" is a new process with the files already in the OS cache.
- The first start after installing, which indexes histories and builds WebView2's profile.
- Frame timing on the display, GPU utilisation and power: they need an elevated ETW session. The
  frame counts are frames composed for the window.
- A precision touchpad or a free-spinning wheel. Only whole notches at a fixed rate were posted.
- What the memory inside a WebView2 process consists of. The private working set also leaves out
  shared pages, among them WebView2's own code.
- Identical layout. The native text column is wider and its lines a little taller, so a screen does
  not hold exactly the same content.
- macOS and Linux.

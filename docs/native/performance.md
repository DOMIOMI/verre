# Performance of the native app and the WebView shell

Measured on Windows only, with `scripts/bench/gui.ps1` (see [scripts/bench](../../scripts/bench/README.md)).

| Build | What it is |
|---|---|
| v0.8.9 | The released WebView shell (the installed `verre-desktop.exe`, copied aside) |
| branch WebView | The same shell built from this branch (`cargo build --release -p verre-desktop --features tauri/custom-protocol`) |
| native | `cargo build --profile native -p verre-native` from this branch, `opt-level = "s"`, with the wheel fix below |

## Machine

AMD Ryzen 9 9955HX (16 cores, 32 threads), 32 GB RAM, NVIDIA GeForce RTX 5070 Ti Laptop (driver
32.0.16.1742), Windows 11 (10.0.26300), WebView2 159.0.4402.78, "balanced" power plan. The window
is 1280×820 at 100 % scaling on a 1920×1080, 300 Hz monitor. The installed Verre was running during
the measurements, and the machine was not reserved for them.

## Results

Medians, with the range where it matters. MB is 2^20 bytes. Memory, CPU and wakeups are summed over
the app's process tree (WebView2 included, no agent processes).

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
| frames drawn, up / down | 878 / 892 | 870 / 900 | 300 / 300 |
| gap between frames p50 / p95, ms | 3.3 / 10 | 3.3 / 10 | 16.7 / 20 |
| longest gap scrolling up, ms | 47 (40–47) | 43 (43–47) | 23 (23–150) |
| CPU up / down, s | 8.4 / 7.9 | 8.3 / 7.7 | 2.3 / 2.2 |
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
- **Scrolling is less smooth.** The native app draws one frame per wheel notch, so each notch jumps
  100 px. Chromium animates a notch over about 19 frames. The native app's lower scroll CPU is partly
  the frames it does not draw. Animating the wheel in the native app would close the gap and cost
  CPU; it has not been done.
- **Occasional hitch scrolling up.** 4 of 45 upward scrolls with the native app had a gap of 150 to
  277 ms between frames (3 of 13 in the benchmark). The WebView's longest was 47 ms in its 6. The
  cause is not found. Reading older history 24 rows ahead instead of 6 did not remove it (2 of 20
  trial scrolls still had one), so that change was dropped. The repeated traces are not in the result
  files.

### Fixed while measuring

The native app scrolled 60 px per wheel notch against the WebView's 100 px: gpui's list takes a
wheel line as 20 px, Chromium as 33.3 px. `apps/native/src/ui/wheel.rs` turns lines into pixels on
Windows. Three notches now move 300 px in both. All numbers above are with the fix.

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

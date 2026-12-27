# Native UI framework prototypes

This compares three ways to rebuild the desktop UI natively: official GPUI through gpui-kit 1.1, the same code on GPUI Fast, and NSH (Native Shell). Measured on Windows on 2026-12-27. Sources are in `prototypes/native-eval/`, raw results in `bench/results/*native*.json`.

## Recommendation

Use **GPUI through gpui-kit 1.1, built with its `gpui-fast` feature**, and keep the code compiling against official GPUI. Confidence is moderate: the Chinese IME has not been typed into yet.

Reasons:

- **Copy can be exact.** No framework's built-in selection spans rows that are off screen (see [Selection](#selection)), so the app has to own the selection either way. gpui-kit gives the two pieces that needs: hit testing that returns Markdown source offsets, and range highlights. NSH reports ends as offsets into the rendered text, which the app would have to map back to Markdown.
- **It is light at idle.** 27 MiB private working set, about 65 context switches per second (all in one NVIDIA driver thread) and 233 ms to the first frame. After scrolling the whole thread it holds 102 MiB, close to NSH's 104 and above official GPUI's 73.
- **A 108 KiB message stays smooth as one list row** (2.1 ms per frame), so its selection stays native: dragging, Shift+click and scrolling within one row copy it byte for byte. Official GPUI needs 30 ms per frame unless the app splits messages into block rows, which turns selection inside a long message into the cross-row problem.
- **The same widgets on every desktop.** GPUI lays out and draws its own widgets on Windows, Linux and macOS; the graphics and text backends differ. NSH uses each OS's text controls and drawing (Direct2D, GTK 4, AppKit), so selection, IME and rendering need checking per OS. macOS was not tested for any candidate.

What it costs: math typesetting has to be built, the app-owned selection has to be built, the Windows IME has a known gap on blur, and screen readers get much less than with NSH.

GPUI Fast is a fork of GPUI maintained by Longbridge (first published 2026-10-06), who also publish gpui-kit and NSH. If it stops tracking upstream, the official engine still works with the same code, at the price of waking on every vsync and splitting long messages.

This would change the answer:

- Typing by hand shows GPUI's IME behaving badly with your input method while NSH's is fine. Then use NSH.
- Screen reader support becomes a requirement. Then use NSH.
- NSH makes its document selection public for `TextView` lists and returns Markdown offsets. Its built-in math, accessibility and system IME would then likely win.

Before starting a rewrite: today's WebView build gets selection, math, accessibility and IME handling from the browser. For scale, `bench/results/20261227-201016-after-desktop.json` shows it at 60 MiB private bytes in the Rust process plus 196 MiB in six WebView2 processes at idle, with the real core and history loaded. The prototypes have no core, so the numbers are not directly comparable. What going native would buy is memory and process count, so measure those with the core attached before committing.

## Candidates

| Name | Versions |
|---|---|
| GPUI | gpui-kit 1.1.0 on `gpui` 0.3.0 (crates.io), syntect with Oniguruma |
| GPUI Fast | the same code with `--features fast` (`gpui-fast` 0.1.24) |
| NSH | `nsh-core`, `nsh-base`, `nsh-platform-windows` 0.11.1, features `highlight` and `math` only |

NSH 0.11.1 was published the day before these measurements, newer than the repository's 7-day preference for dependencies allows. It was used to judge the current state.

## What was built

The same spec in each:

- A deterministic thread of 2,000 messages: Chinese and English Markdown, headings, lists, tables, fenced code in eight languages, inline and display math, six 600-line tool outputs and one message of exactly 108 KiB at index 1001. Every message ends with a unique marker such as `(m0900)`.
- A virtualized list that opens at the bottom, Markdown with code highlighting, and a multiline composer.
- Scenarios run from inside the app: `idle`, `scroll` (the whole thread, 400 px per frame), `big` (only the 108 KiB message, 40 px per frame), `stream` (800 chunks at 40 per second into the last message, then 200 more while scrolled up), `select`.

Each executable takes a `--scenario` flag, runs it, prints its metrics as `EVENT <name> <json>` lines and exits. Selection checks are deterministic and ran once per build. GPUI gets input through `Window::dispatch_event`. NSH gets window messages posted to its own window from inside the process. Scripted windows open without taking focus. The clipboard was never touched: selected text is read from each framework's API.

Release profile as in the app: `opt-level="s"`, thin LTO, 4 codegen units, strip, `panic="abort"`.

## Measurements

Ryzen 9 9955HX, RTX 5070 Ti Laptop (both frameworks drew on it), Windows 11 build 26300, primary display 1920x1080 at 300 Hz, rustc 1.100. Medians of 3 runs. MiB throughout.

| | GPUI | GPUI Fast | NSH |
|---|---:|---:|---:|
| Executable | 15.1 | 16.1 | 14.0 |
| LZMA compressed | 4.7 | 5.0 | 5.0 |
| First frame, ms | 330 | 233 | 332 |
| First frame with content, ms | 336 | 247 | 340 |
| **Private working set / private bytes** | | | |
| 15 s idle | 26 / 82 | 27 / 83 | 58 / 109 |
| 15 s idle, no composer | 26 / 82 | 27 / 82 | 25 / 70 |
| After streaming | 43 / 99 | 45 / 102 | 89 / 143 |
| After scrolling 2,000 messages | 73 / 129 | 102 / 167 | 104 / 162 |
| After scrolling the 108 KiB message | 76 / 133 | 93 / 150 | 148 / 205 |
| **Idle** | | | |
| CPU, % of one core | 2.1 | under 0.1 | 0.8 |
| Context switches per second | 789 | 65 | 101 |
| Wakes every vsync | yes | no | no |
| Threads | 114 | 114 | 56 |
| **Scrolling 2,000 messages** | | | |
| Main-thread ms per frame, p50 / p95 / max | 1.7 / 3.3 / 21 | 1.9 / 3.6 / 31 | 1.3 / 2.3 / 6 |
| Frame interval ms, p50 / p95 / max | 3.5 / 5.9 / 26 | 3.6 / 6.2 / 34 | 3.4 / 5.9 / 26 |
| Process CPU, ms | 4,781 | 5,453 | 5,063 |
| **Streaming 20 s** | | | |
| Main-thread ms per frame, p50 / p95 / max | 2.2 / 3.7 / 10 | 2.7 / 4.6 / 10 | 1.0 / 1.9 / 4 |
| Process CPU, ms | 4,453 | 3,891 | 2,078 |
| Pinned to the bottom, max gap | 0 px | 0 px | 0 px |
| Moved while scrolled up | no | no | no |
| **108 KiB message as one row** | | | |
| First content, ms | 613 | 418 | 499 |
| Main-thread ms per frame, p50 / p95 / max | 30 / 42 / 60 | 2.1 / 2.9 / 50 | 2.2 / 3.4 / 5 |
| **Same message split into 780 block rows** | | | |
| Main-thread ms per frame, p50 / p95 / max | 0.9 / 1.6 / 5 | 1.1 / 1.9 / 11 | not run |

How to read it:

- Main-thread time is not the same work in each. GPUI lays out on the main thread. NSH lays out on its engine thread, and its number is drawing plus applying updates, from its built-in frame monitor (median of the per-second percentiles). Process CPU for the same scroll or stream is the like-for-like column.
- First frame: the callback after the first draw (GPUI), or the moment the newest row first has a size (NSH). With content: one frame after the newest row's Markdown is parsed (GPUI), or two frames later (NSH). Both count from process creation.
- Idle CPU and context switches cover about 42 s.
- The memory gap at idle is the composer. NSH's is a system RichEdit control, which loaded the machine's third-party Chinese input method (Metasequoia) into the process even without focus. GPUI did not load it while unfocused. Once someone types Chinese in either, the input method is in both processes; that cost was not measured for GPUI.
- GPUI's 103 NVIDIA driver threads account for most of its thread count. NSH creates its device with `D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS` and gets 36.
- NSH's worker pool grows while scrolling the 108 KiB message (191 threads right after the run). In a separate check they had mostly exited 25 s later.

### Two GPUI settings that matter

- **Highlighter regex engine.** gpui-component's syntect build uses `fancy-regex` and compiles each grammar on the UI thread at first use. That stalled a frame for 352 to 376 ms. Adding `syntect` with `regex-onig` brought the worst frame to 18 to 22 ms (`*-native-highlight-regex.json`). gpui-kit's main branch does not compile with Oniguruma, so this needs attention at the next upgrade.
- **Long messages.** A non-scrollable `TextView` lays out every block on every frame. Either split messages into block rows or use GPUI Fast.

## Selection

The built-in selection of all three works inside one list row. It fails across rows that are not on screen.

Test: select messages 900 to 1150 (251 messages, including the 108 KiB one and a tool output), mostly unrendered at the start, and compare the framework's selected text byte for byte with the Markdown source.

| | gpui-kit 1.1.0 (both engines) | gpui-kit main (unreleased) | NSH 0.11.1 |
|---|---|---|---|
| Drag within one screen | works | works | works |
| Drag, Shift+click or jump within the one 108 KiB message | 110,592 bytes, identical | identical | 101,026 bytes of rendered text (drag and jump; Shift+click not possible to script) |
| Drag while scrolling past the anchor | **cleared** (0 bytes) at the first step that scrolls the anchor row away | keeps rows that were painted; cleared at the 108 KiB row | ends kept, but the copy holds only mounted rows: 11 of 251 |
| Press, jump, then drag or Shift+click | 0 bytes | 0 bytes | drag: 3.8 KB of 256 KB (mounted rows) |
| Select All over the list | not tested | not tested | 15 of 2,000 messages |
| Copied form | Markdown, re-serialized | Markdown, re-serialized | rendered text |
| App-owned selection | 256,024 bytes identical, no rows rendered between | same | identical for whole messages |

Details:

- **gpui-kit 1.1.0** clears a window selection when the row holding its anchor leaves the virtual list. Across messages, a user cannot select much more than one screen. Within a screen, a plain message copied byte for byte, but three messages with display math came out with `$$ … $$` rewritten as a code fence (925 bytes against 923).
- **gpui-kit main** (commit `205a0ad`) adds row retention for wheel and touch scrolling. Over messages 1150 to 1390 one drag selected all 241, and 213 were verbatim (94,121 bytes against 94,131). Over 150 to 350, which includes a 600-line tool output, all 201 were selected and 174 verbatim. Over 900 to 1150 the selection cleared at the 108 KiB message. A jump still loses it, by design: rows that never painted are unknown to the framework.
- **NSH** documents that a virtualized list's selection covers mounted rows only, and it does. The copy is rendered text: heading marks are gone, tables are tab-separated and display math is missing altogether (its documentation says it copies as `$$…$$`). Its selection events do name both ends correctly as row key and offset, also after a jump.
- **App-owned selection** takes the two ends from the framework and everything between from the thread data. The middle is therefore exact by construction. What the test shows is that both frameworks report usable ends without rendering the rows between. GPUI's ends come from `TextViewState::source_offset_for_point` as source offsets, so partial first and last messages can be exact too (tested at message boundaries only), and `set_range_highlights` can draw the selection on rows as they appear. NSH's ends are rendered-text UTF-16 offsets. The prototypes do not implement the drag handling, auto-scroll, highlighting or copy command of such a selection.

One scripted drag that paused over a table and then scrolled one step ended with a single table cell's text (6 bytes) in all three GPUI builds. It was not investigated.

NSH has an internal document-selection API (`__selection_document`, used by its `DiffView`) that covers unmounted lines. It is marked as not public and does not reach `TextView`'s own texts.

## Rendering

- Both highlight code with syntect. NSH typesets inline and display math (RaTeX). gpui-kit has no math renderer: display math shows as a code box and inline math as `$…$`. Its Markdown plugin API can host one, and NSH's RaTeX crates are a candidate.
- Both render CJK mixed with Latin text correctly in the screens checked.

## IME (from source; not typed into)

**GPUI 0.3.0 on Windows** uses IMM32. The widget draws the composition. The candidate window is placed at the caret when a composition starts and again when the input reports new character positions, which gpui-kit's input does. The IME is detached while no text field has focus. GPUI Fast has the same code.

The gap is blur. The backend completes a composition only when the window stops accepting text, so moving between two inputs ends nothing. gpui-kit 1.1.0 turns the pending text into plain text in the old field (gpui-kit #4823), but Windows is not told, so the candidate window can stay open. That needs a `cancel_ime` hook: [zed-industries/gpui#218](https://github.com/zed-industries/gpui/issues/218) is still open, and [PR #663](https://github.com/zed-industries/gpui/pull/663) was closed without merging. gpui-kit tracks it as [#4181](https://github.com/longbridge/gpui-kit/issues/4181).

**NSH** hosts a windowless RichEdit control, so composition, candidate placement and spell checking are Windows' own. On blur it completes the composition, or cancels it when the app replaced the value.

## GPU and software fallback (from source)

- **GPUI on Windows:** Direct3D 11 on the first DXGI adapter that yields a device. There is no explicit WARP path; software rendering happens only if enumeration reaches the Microsoft Basic Render Driver. Device loss is handled. On Linux it uses wgpu and Vulkan.
- **NSH on Windows:** a hardware Direct3D 11 device, otherwise WARP explicitly; drawing through Direct2D and DirectWrite.

## Accessibility (UI Automation, message 901 on screen)

| | GPUI (both engines) | NSH |
|---|---|---|
| Elements | 4 | 106 |
| Message text and code | one unnamed `Document` per visible message, readable through `TextPattern` | a `Text` element per paragraph and code block |
| Math | the TeX source as text | a `Group` named by its TeX |
| Role labels ("Assistant") | not exposed | exposed |
| Headings, code structure | flat text | paragraphs separate, no heading role seen |
| Composer | `Edit` named "Message Assistant…" | `Edit` without a name |

Neither exposes rows outside the viewport.

## Linux

The GPUI prototype builds in WSL Ubuntu 24.04 (30 MiB binary) and ran `idle`, `scroll`, `stream` and `select` on a virtual X server with Mesa's software Vulkan. Selection behaved as on Windows. Resident memory was 192 MiB with 177 threads under software rendering, and scrolling ran at Xvfb's 60 Hz. NSH's GTK 4 backend was not tried.

## NSH web output and phones

`nsh package --target web` built the Rust transcript into a static site: 5.8 MB of WebAssembly (1.8 MB with Brotli) plus 0.3 MB of JavaScript; all Brotli files together are 2.9 MB. In headless Edge emulating a 390x844 phone on this desktop, first contentful paint was 1.4 s from localhost. The page opened at the bottom, wrapped Chinese and English correctly and had a real `textarea` composer. Display math showed as TeX source here (not investigated).

It is usable, and it is not a reason to choose NSH. Layout is computed in WebAssembly and positioned absolutely, with text measured through a canvas. Selection has the same mounted-rows limit, and phone browsers select only text marked selectable. The current React UI already serves phones with the browser's own layout and KaTeX.

## Risks

- **Selection is the largest piece of work** under any candidate, and the web UI gets it from the browser today.
- **API churn.** gpui-kit shipped 0.12, 0.13, 1.0 and 1.1 between 2026-11-30 and 2026-12-21. NSH shipped 0.10.0 to 0.11.1 between 2026-12-16 and 2026-12-26, and its first release was 2026-10-17.
- **Fork dependency** (GPUI Fast), described above. It also kept more memory than official GPUI after a full scroll (102 against 73 MiB).
- **NSH window model.** In 0.11 the host window never shows; an app that does not declare a window runs invisibly with no error.
- **IME and accessibility gaps** in GPUI, described above.

## Test the IME by hand

Built executables, under `prototypes/native-eval/` in the worktree:

| Candidate | Path |
|---|---|
| GPUI Fast (recommended) | `gpui\target-fast\release\verre-eval-gpui.exe` |
| GPUI | `gpui\target\release\verre-eval-gpui.exe` |
| NSH | `nsh\target\release\verre-eval-nsh.exe` |

Start one with no arguments (double-click or from PowerShell). It opens focused at the bottom of the thread and stays until closed. In the composer, try: the candidate window's position while typing pinyin, also after the box grows to several lines; Enter while composing; clicking elsewhere mid-composition, then typing again; switching windows mid-composition.

## Reproduce

From the repository root:

```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
cargo test --manifest-path prototypes/native-eval/common/Cargo.toml

cargo build --release --manifest-path prototypes/native-eval/gpui/Cargo.toml --target-dir prototypes/native-eval/gpui/target
cargo build --release --manifest-path prototypes/native-eval/gpui/Cargo.toml --target-dir prototypes/native-eval/gpui/target-fast --no-default-features --features fast
cargo build --release --manifest-path prototypes/native-eval/nsh/Cargo.toml --target-dir prototypes/native-eval/nsh/target

# About 10 minutes each; writes bench/results/<time>-native-<name>.json.
pwsh prototypes/native-eval/measure.ps1 -Candidate gpui
pwsh prototypes/native-eval/measure.ps1 -Candidate gpui-fast
pwsh prototypes/native-eval/measure.ps1 -Candidate nsh

pwsh prototypes/native-eval/gpui-main.ps1          # selection on gpui-kit main
wsl bash prototypes/native-eval/linux.sh           # GPUI on Linux
wsl bash prototypes/native-eval/web.sh             # NSH web package
```

`linux.sh` and `web.sh` list their packages at the top. `web-probe.ps1` says how to serve the web package and then loads it in headless Edge. Each executable also takes `--scenario idle|big|scroll|stream|select`, `--hold <seconds>`, `--at <message>`, `--from`/`--to`, `--chunk`, `--no-composer` and `--out <file>`.

The regex comparison was run by removing the `syntect` line from `gpui/Cargo.toml`, building into a second target directory and running `--scenario scroll` three times with each executable.

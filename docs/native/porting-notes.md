# Porting notes for the native app

Practical rules for anyone adding a screen or feature to `apps/native`. Read `AGENTS.md`
(product rules) and the relevant `docs/native/inventory/*.md` first; the inventory lists every
behaviour to reproduce, with web source lines.

## Layout

- `crates/verre-client`: UI state and rules with no I/O, ported from `apps/web/src/state` and
  friends. Put logic here with unit tests; views only render and forward input.
- `apps/native/src`: GPUI views (`ui/`), theme, window placement, desktop integration.
- The core runs in-process (`backend.rs`). UI code talks to it through `Model`:
  `model.update(cx, |m, cx| m.act(cx, |store| ...))`, or `model.ask::<T>(cx, "method", params)`
  for a one-off answer. Store methods send RPCs; see `store/*.rs` before adding new ones.
- Settings pages live in `ui/settings/`: one file per section, `impl SettingsView { fn x(&mut self,
  window, cx) -> AnyElement }`, wired in `settings/mod.rs` (`page`, `commit`, per-section
  `State`). Use `parts.rs` (`section_title`, `subtitle`, `group`, `row`, `switch`, `segmented`,
  `select`, `note`) and `SettingsView::field` for text inputs.

## Conventions and traps

- Sizes are design pixels: `widgets::dp(n)` (= web `px`, scales with zoom). `px()` only where the
  API demands `Pixels` (dialog widths, popup menu sizes, list overdraw, window options).
- Colours come from the palette: `theme::color(cx, "mutedForeground")`, role names as in
  `themes.ts`. Component colours are set through `Theme::update`, never `Theme::global_mut`.
- Text: `store.tr("key")` / `store.trv("key", &[("n", "1")])`. Keys come from
  `crates/verre-client/assets/i18n.json` (generated from the web; never invent one). A missing key
  panics in debug. Native-only strings go in `assets/native-i18n.json`, all 8 locales.
- Icons: `widgets::icon(name, size, color)` / `widgets::lucide(name)`. Lucide icons outside the
  kit's default bundle must be listed in `assets.rs` (`icon_assets!`); a test checks this. Every
  lucide icon is served with the web's 1.75 stroke. Icon buttons are `widgets::icon_button` (the
  web's `icon-sm`, 28px) and `icon_button_xs` (`icon-xs`, 24px), both muted like `ghost-muted`.
  Spinners are `widgets::spinner()`, the web's ring arc turning evenly; the kit's own spinners get
  the same arc, since its `loader` icon is served as `loader-circle`.
- Type: Inter is bundled (`assets/fonts`). `theme::style_root` sets the web's line height and the
  CJK fallbacks on the window root; views should not set their own line height for UI text. No
  OpenType features are turned on: the web's CSS asks for Inter's `cv11`/`ss01`, but the Inter it
  ships lacks them, so it draws the default glyphs. The Markdown view ignores its container's text
  colour: muted replies are faded with `opacity` instead.
- Markdown: `ui/markdown.rs` uses the kit's public base `TextView` with a complete style, because
  the component wrapper cannot set the muted colour, which the kit also paints checked task items
  with. On a kit upgrade, compare that style with the kit's `base_text_view_style`.
- Agent marks of one colour are tinted SVG masks (the generator records the colour); GPUI's
  `img()` shrinks without mipmaps, so give any picture mark a small intrinsic size.
- GPUI draws a shadow under the whole box, so a see-through surface with one turns grey:
  blend it over the window first (`widgets::over_background`). Settings cards are
  `parts::card_surface`; dialogs are `dialogs::frame` with their buttons in `dialogs::footer`.
- Hover styles cannot change layout. A control that should take room only under the pointer is
  drawn from hover state (see the sidebar's thread rows), not hidden with `invisible`.
- Wheel: views only see pixel scroll events. `ui/wheel.rs` eases a mouse notch into one event per
  frame, so a scroll listener must not count events.
- Keys: shortcuts are matched in `ui/shell.rs` against saved bindings
  (`verre_client::keyboard`). Do not add global GPUI key bindings. A control that records a key
  sets `keys::Capture`.
- Controls inside a window drag region (`chrome::drag_region`) need `.occlude()` or Windows treats
  the click as a title bar drag.
- Dialogs: `dialogs::confirm` / `confirm_closing`, or `window.open_dialog`.
- Component APIs: read the crate source under
  `~/.cargo/registry/src/*/gpui-component-1.1.0`, `gpui-base-1.1.0`, `gpui-fast-0.1.24`.
- Keep web behaviour exactly (order of items, defaults, confirmations, toasts, disabled states).
  A web bug may be fixed in native, but report it.

## Conversation selection

The list draws only the rows in view, so the app owns the selection; no view in the timeline
uses GPUI's own (`TextView::selectable(false)`, no `SelectableText`).

- `verre_client::selection` holds the model: a position is (timeline item, text in that item,
  byte offset). Markdown offsets index the source as shown, which is what
  `TextViewState::source_offset_for_point` reports. A copy is built from the items, so it needs
  no rows. `Reader` lists a row's selectable texts and must follow what the timeline draws.
- `ui/timeline_select.rs` registers each painted text, reads the pointer, scrolls at the edges,
  paints the selection and writes the clipboard. A new selectable text needs a `Reader` entry and
  a `Paint::markdown` or `Slot` around its view, under the same key.
- Per frame it looks only at the rows in view and the two rows where the selection ends.

Copied, in reading order: user message text (all of it, also when clipped), agent messages,
thoughts and tool details that are open (text, command, output, diff lines, input and output
data), and plan entries. Left out: fold lines and what a closed fold holds, a running turn's
steps behind "earlier", closed details, row labels, diff file headers,
buttons, times, turn footers, notices, request cards and attachments. Output past 1000 lines is
not drawn, so it is not copied either.

The layout follows the browser: a line break between messages, a blank line after a paragraph or
heading, one line per list item, table row and code line, tabs between table cells, no list
markers, math as its source. On Windows the clipboard holds CRLF text and HTML.

"Every loaded message" bounds Select All: older history that has not been read is not in it.
## Math, diagrams and charts

- `verre_client::math` finds formulas by the web's rules; `markdown::display` wraps each one so
  the parser's math node holds the source as typed, which is what a selection copies.
- `rich.rs` turns TeX and Mermaid into SVG; diagram SVG goes through `sanitize` before it is
  rasterized or saved. `ui/rich.rs` holds the Markdown plugins and caches, `ui/chart.rs` the
  `visualize` charts.
- The packaged `native` profile unwinds and `rich.rs` catches a panic inside RaTeX or merman; see
  [packaging.md](packaging.md).

## Verifying

```powershell
$env:PATH="$env:USERPROFILE\.cargo\bin;$env:PATH"
$env:CARGO_PROFILE_DEV_DEBUG="0"   # debug symbols take ~40 GB; keep them off
cargo build -p verre-native --features driver
cargo clippy -p verre-native -p verre-client --all-targets -- -D warnings
cargo test -p verre-client -p verre-native
```

Disk is tight: keep the variable above set in every cargo command, and do not build release or
add new target directories without need. Do not touch `prototypes/**/target`.

**Privacy: tests must never see the user's real sessions.** `VERRE_HOME` alone is not enough:
agent histories are read from the user's home, and Codex finds its home on Windows without
`USERPROFILE`. In the same command that starts the app, point every agent home at an empty
temporary folder, and disable every built-in agent in `$VERRE_HOME\config.json` (the file is
`config.json`; a `settings.json` is silently ignored) before the first launch:

```json
{ "agents": { "codex": { "enabled": false }, "claude": { "enabled": false }, "...": "every preset" },
  "customAcpAgents": [{ "id": "fake", "name": "Fake", "command": "<node.exe>",
    "args": ["<repo>/crates/verre-core/tests/fixtures/render_acp.mjs", "<temp work dir>"] }] }
```

```powershell
$t="$env:TEMP\verre-test"; New-Item -ItemType Directory -Force "$t\verre","$t\user\AppData\Roaming","$t\user\AppData\Local" | Out-Null
$env:VERRE_HOME="$t\verre"; $env:USERPROFILE="$t\user"; $env:HOME="$t\user"
$env:APPDATA="$t\user\AppData\Roaming"; $env:LOCALAPPDATA="$t\user\AppData\Local"
$env:CODEX_HOME="$t\user\.codex"; $env:CLAUDE_CONFIG_DIR="$t\user\.claude"; $env:DSH_HOME="$t\user\.dsh"
$env:PATH="C:\Windows\System32;C:\Windows"   # no agent binary is found
```

(Set these only for the app process; cargo needs the real profile.) A narrowed `PATH` is not enough on Windows: Verre also reads the saved `PATH` from the registry, so point every built-in agent's `binaryPath` in the temporary `config.json` at a file that does not exist, and disable it. Test with fake ACP agents
from `crates/verre-core/tests/fixtures` added as custom agents.

Screenshots: run `target\debug\verre-native.exe` with that environment, `GPUI_KIT_DRIVER=stdin`,
`GPUI_KIT_DRIVER_SIZE=1280x820`, and pipe one command per line: `wait 3000`, `key ctrl-,`,
`click 360 137`, `scroll 800 500 0 -700`, `type text`, `screenshot <abs.png>`, `quit`. Click
coordinates are logical; screenshots may be 1.5x. Look at the screenshots. Never send a prompt to a
real agent; do not sign in, pair devices or change files of any agent. A running release app
(`D:\Software\Verre`) must not be touched. Delete the temporary folder afterwards.
## Git

Only the `native` branch in this worktree. Small commits, no AI attribution:
`git -c user.name=EveningStudy -c user.email=137997172+EveningStudy@users.noreply.github.com commit -m "..."`.
Never push, tag, merge to main or create branches. Run `cargo fmt --all` before committing.
Stop any app you started and delete temporary files you made.

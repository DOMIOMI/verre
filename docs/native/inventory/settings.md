# Inventory: settings, appearance, preferences, translations

Scope: the React UI as it exists at `9633b22` (0.8.9), for a 1:1 port to a native Rust UI. Everything here comes from reading source; nothing was built or run.

## Legend

Source abbreviations (line numbers follow a colon):

| Tag | File |
|---|---|
| SV | `apps/web/src/components/settings/SettingsView.tsx` |
| TS | `apps/web/src/components/settings/ThemeStudio.tsx` |
| FP | `apps/web/src/components/settings/FontPicker.tsx` |
| CA | `apps/web/src/components/settings/CustomAgents.tsx` |
| AD | `apps/web/src/components/settings/agentDraft.ts` |
| PR | `apps/web/src/state/prefs.ts` |
| CP | `apps/web/src/state/corePrefs.ts` |
| TH | `apps/web/src/styles/themes.ts` |
| FN | `apps/web/src/lib/fonts.ts` |
| KB | `apps/web/src/lib/keyboard.ts` |
| NT | `apps/web/src/lib/notifications.ts` |
| CSS | `apps/web/src/index.css` |
| I18 | `apps/web/src/i18n/index.ts` |
| HT | `apps/web/src/api/HostTransport.ts` |
| ST | `apps/web/src/state/store.ts` |
| UP | `apps/web/src/state/updates.ts` |
| DC | `apps/web/src/lib/desktopChrome.ts` |
| PX | `crates/verre-proto/src/rpc.rs` |
| CR | `crates/verre-core/src/server/rpc.rs` |

Storage notation:

- **cfg `x`**: field of core `Settings` (PX:1422), file `~/.verre/config.json`, read with `settings.get`, written with `settings.update` (JSON merge patch).
- **prefs `x`**: field of the per-device preferences blob, `~/.verre/state.json` → `prefs.<device key>` (`local` for the local desktop, the device id for a paired device), read with `prefs.get`, replaced whole with `prefs.set`.
- **web**: browser storage only. **os**: operating system. **core**: other core state. **mem**: not persisted.

Availability terms:

| Term | Meaning | Source |
|---|---|---|
| canManage | `app && (!app.remoteClient \|\| app.manageHost)` for the shown machine | ST:2786 |
| remoteDevice | this page is a paired device of the machine that serves it (`device.remoteClient`) | ST:2796 |
| local | `app && !app.remoteClient`; false while another host is shown | ST:2791 |
| embeddedCore | desktop shell running its own core | DC:13 |
| desktop | `chrome != "web"` | DC:44 |
| hostMode | the window shows another saved host (`?host=`) | `apps/web/src/api/hosts.ts` |

"App" below means run the desktop app, "browser" means a paired device.

## 1. Settings sections

### 1.0 Settings shell, persistence and permissions

| ID | Control and behaviour | Storage | Source | How to verify |
|---|---|---|---|---|
| SET-001 | Ten sections in fixed order, each with an icon: General, Threads, Appearance, Notifications, Keyboard, Agents, Voice, Remote access, Storage, About. Left column `w-52` at width ≥ md; below md a horizontally scrolling strip with hidden scrollbar. Current item highlighted (`aria-current=page`). Content column max width 42rem, centred. | mem (route) | SV:150, 179-235 | Resize across 768px; tab through nav. |
| SET-002 | Route `/settings/<section>`; no section or an unknown one opens General. Clicking a nav item replaces the history entry. Settings routes are never remembered as the "last thread". Entry points: sidebar gear (General), update pill (About), command palette (General, Appearance), agent picker "Manage agents" (Agents), voice button (Voice), host switcher "Manage other hosts" (Remote). | mem | ST:138-142, 239-242, 396; SV:199 | Open each entry point; open `/settings/bogus`. |
| SET-003 | Header: "Settings" title, mobile sidebar button, window drag region with platform chrome padding. | — | SV:184-192 | Drag window by header on Windows/macOS. |
| SET-004 | About nav item shows a primary-colour dot when an update is offered. | mem | SV:182, 208; UP:135 | Mock `?update`. |
| SET-005 | hostMode banner at top of a section: "These settings belong to {host}." for Agents, Storage; "…belong to this computer, not to {host}." for Appearance, Notifications, Keyboard, Voice, Remote. No banner for General, Threads, About; their host-owned rows carry a host chip (server icon + truncated host name, full name as tooltip). | — | SV:165-177, 214-218 | Mock `?hosts=…&host=…`, visit every section. |
| SET-006 | hostMode routing of `settings.get/update`: keys `voice`, `notifications`, `notificationsEnabled`, `closeToTray`, `externalEditor`, `remoteResume`, `port` go to **this computer's** core; all other keys (`agents`, `customAcpAgents`, `idleReleaseMinutes`, `autoTitle`, `autoUpdate`) go to the **host's** core. Results are merged into one `Settings`. Once the host's settings have been read, a patch of only device keys does not wait for an offline host. Methods `voice.* prefs.* push.* remote.* hosts.*` and `app.notify/setBadge/checkUpdate/installUpdate` go to this computer; everything else to the host. | cfg on two cores | HT:4-14, 93-124 | Open Settings, take the host offline, change alert style; it must succeed. Change idle release; it must land in the host's `config.json`. |
| SET-007 | Each settings block calls `settings.get` on mount; failures toast. `settings.update` failures toast and return null; the control keeps showing the saved value. | cfg | SV:273-292 | Submit an invalid voice URL. |
| SET-008 | Core permission rule: `settings.update` needs the local desktop, except a host-managing device may patch only `idleReleaseMinutes`, `autoTitle`, `autoUpdate`, `notifications`, `agents.<id>.enabled`. Remote `settings.get` masks every env value as `***`. `remote.set`, `remote.createPairing`, `hosts.*` are local only. | — | CR:702-760, 815-845 | Test `management_never_accepts_launch_configuration`. |
| SET-009 | Row layout: label and hint on the left, control on the right; below a 32rem container width the control wraps under the text, right aligned. Rows are grouped in rounded bordered cards with dividers. | — | SV:246-262 | Narrow the window to 500px. |

### 1.1 General

| ID | Control and behaviour | Storage | Source | How to verify |
|---|---|---|---|---|
| SET-010 | **Language** menu: System (default), English, 简体中文, 繁體中文, 日本語, 한국어, Español, Deutsch, Français. Each item carries its `lang` tag. Applies immediately, sets document `lang` (`zh` → `zh-CN`). The core watches `prefs.local.language` and relabels the tray menu. `?lang=` overrides for one session. | prefs `language` | SV:1903-1927, 1946-1948; PR:19-67, 672-690; `service.rs:2654` | Pick each language; check tray menu text; restart. |
| SET-011 | Note "The settings below can only be changed on the computer running Verre." when not canManage. | — | SV:1949 | Browser without host management. |
| SET-012 | **External editor** menu: Auto (default, saved as null), Cursor, VS Code, Zed, System default. Custom command reveals a field for a command with `{file}` and `{line}`. Disabled for remoteDevice or before settings load. Used by "Open in editor". | cfg `externalEditor` (device) | SV:1877-1901, 1952-1954 | Choose Zed, open a file; set `"externalEditor":"vim"` in config and reopen. |
| SET-013 | **Release idle agents after** number field, minutes, default 60, `min=0`, 0 disables. Commits **on blur only** (Enter does nothing). Value = `max(0, round(Number(x) or 0))`; unchanged value just reformats. Disabled unless canManage. Host chip in hostMode. | cfg `idleReleaseMinutes` u32 (host) | SV:1937-1941, 1955-1971 | Enter `-3`, `abc`, `2.6`; blur; expect 0, 0, 3. |
| SET-014 | Subheading **Running in the background** with SET-015/016, shown only when embeddedCore and not remoteDevice. | — | SV:1973-1981 | Browser: group absent. |
| SET-015 | **Start at sign-in** switch. Row hidden until the OS answers (null outside the shell). Toggle calls the desktop command and shows the state the OS reports back; errors toast; disabled while saving. Verre keeps no copy. Login start opens in the tray without a window. | os login items | SV:1157-1184; DC:142-160; `apps/desktop/src-tauri/src/autostart.rs` | Toggle, check OS startup apps, sign out/in. |
| SET-016 | **Keep running when the window closes** switch, default off. | cfg `closeToTray` (device) | SV:1115-1133 | Enable, close window: tray stays, paired device stays connected. |

### 1.2 Threads

| ID | Control and behaviour | Storage | Source | How to verify |
|---|---|---|---|---|
| SET-020 | Subheading **Usage & limits**. **Show rate limits in composer** segmented: Off / Remaining (default) / Used. Off sets only `composerShowLimits=false` and keeps `usageDisplay`; the other two set both. | prefs `composerShowLimits` (default true), `usageDisplay` `remaining`/`used` | SV:1989-2017; PR:735-748 | Choose Used → Off → check `usageDisplay` still `used`; agent cards still read "% used". |
| SET-021 | **Show context usage in composer** switch, default on. | prefs `composerShowContext` | SV:2018-2020 | Toggle; context ring appears/disappears. |
| SET-022 | Subheading **Sidebar & history**. **Sidebar order** segmented: Projects first (default) / Quick chats first. | prefs `sidebarOrder` `projects`/`quickChats` | SV:2024-2033 | Toggle and look at sidebar. |
| SET-023 | **Active project window** segmented: 7d / 14d (default) / 30d / All (=0) / Custom. Custom shows a number field (1–3650, unit "days") that commits on blur or Enter; value rounded; non-positive or non-numeric reverts; above 3650 clamps. Custom is preselected when the stored value is not 7/14/30/0. Drives the sidebar "Older projects" fold and the new-thread project picker. Loader accepts any finite value ≥ 0. | prefs `sidebarActivityDays` | SV:1824-1875, 2034-2036; PR:366-368, 692 | Enter `0`, `5000`, `2.5`; expect revert, 3650, 3. |
| SET-024 | **Hide disabled agents' history** switch, default **on**. Filtering the sidebar by that agent still shows its threads. | prefs `hideDisabledAgentHistory` | SV:2037-2039; ST:1322 | Disable an agent; its threads vanish until filtered for. |
| SET-025 | Subheading **Conversation titles**. **Title new conversations automatically** switch, default off. Label names installed agents with `sessionManagement.autoTitle` ("… (X, Y only)"); with none, hint says so. Disabled while loading/saving, unless canManage, or when no capable agent and it is already off. Host chip in hostMode. Hint states the extra model request. | cfg `autoTitle` (host) | SV:1085-1113 | With no capable agent and value true, it can still be turned off. |
| SET-026 | Subheading **Permissions**. **Remember bypass permissions** segmented: Per project (default) / Global. Decides where danger-mode choices are stored and read in `agentOptions`. | prefs `bypassMemoryScope` `project`/`global` | SV:2045-2057; PR:761-859 | Choose a bypass mode in project A, open project B under each scope. |

### 1.3 Appearance

| ID | Control and behaviour | Storage | Source | How to verify |
|---|---|---|---|---|
| SET-030 | **Appearance mode** segmented with icons: Light / Dark / System (default). System follows OS changes live. A custom theme with a single appearance overrides this. Mode switch suppresses transitions for one frame. `?theme=` overrides for a session. | prefs `theme` | SV:2134-2144; PR:458-518, 531-540 | Switch OS theme while on System. |
| SET-031 | **Themes** gallery, groups "Paper & Warm" (4), "T3 Code & Classics" (6), "Custom" (only if any); 2 columns, 3 at ≥ sm. Card: miniature app drawn from that theme's tokens in the current preferred mode, name, "Light only"/"Dark only" tag for single-appearance customs, ring and check on the active one. Click applies. Unknown id falls back to `default`. | prefs `themeId` (default `default`) | TS:47-132, 138-241; TH:825-837 | Apply each card; delete the stored id by hand. |
| SET-032 | Card actions appear on hover or keyboard focus, always on touch. Built-in: **Customize** (opens editor with a full copy named "{name} (custom)", appearance both). | — | TS:85-123, 164-168, 181-190 | Keyboard tab onto a card. |
| SET-033 | Custom card actions: **Edit**, **Export JSON** (copies to clipboard, toast), **Delete** needing a second click ("Click again to delete", red; pointer leaving the button resets). Deleting the active theme switches to `default`. Toast "Deleted {name}". | prefs `customThemes`, `themeId` | TS:134-136, 193-236; PR:556-563 | Delete active custom theme. |
| SET-034 | **New theme**: copy of the active theme named "My theme". From built-in: all roles of both modes. From custom: same appearance and overrides, both seeds filled. New id `custom-<base36 time><4 random>`. | prefs `customThemes` (on save) | TS:148-160; TH:871-886 | Create from each kind. |
| SET-035 | **Theme editor** side panel (23rem, right) or bottom sheet on narrow screens, transparent backdrop, live preview of the whole app. Nothing persists until Save. Close button, Cancel, Escape and outside click (dialog default) discard. Preview never writes `themeBg`/boot colours. Initial focus on name. | mem until save | TS:316-459; PR:465-528 | Edit, press Escape; app reverts. |
| SET-036 | Editor fields: **Name** (max 60; empty keeps previous), **Appearance** Light / Dark / Light & Dark (default: theme's), **Editing** Light/Dark segmented when both. Save keeps only the seeds and overrides of the chosen appearance, applies the theme, toasts "Saved {name}". | prefs `customThemes`, `themeId` | TS:300-314, 342-349, 383-406 | Save "Light" from a both-theme; reopen. |
| SET-037 | **Quick accents** (sets Accent): cobalt `#2563eb`, terracotta `#c96442`, amber `#b46a1f`, sage `#2f855a`, teal `#0d9488`, rose `#be4b6b`, violet `#7c3aed`, slate `#475569`. In dark mode each is mixed 22% toward white per channel, rounded. Selected ring when resolved accent equals it. Localised tooltips. | draft | TS:243-263, 407-430 | Click in both modes, read hex field. |
| SET-038 | **Colors**: Canvas, Sidebar, Accent, Text, Card / Input, Message bubble. Each has a swatch opening the system colour picker (value = colour resolved to hex) and a text field accepting any safe CSS colour, applied as typed; invalid text gets red border + "Not a valid color" tooltip and reverts on blur. Changing a seed removes that role's override and its dependants (SEED_DEPENDENTS, TH:103). | draft | TS:265-298, 431-440; TH:888-896 | Import a theme with overrides, change Canvas, check borders follow. |
| SET-039 | Warning when contrast(Text, Canvas) < 4.5: "Text contrast is low ({ratio}:1)…", one decimal. Does not block saving. | — | TS:337-340, 434-439; TH:196 | Set Text ≈ Canvas. |
| SET-040 | Editor **Copy JSON** exports the draft as it would be saved; toast. | clipboard | TS:446-449; TH:941 | Paste into Import. |
| SET-041 | **Import JSON** dialog: textarea with JSON placeholder, **Choose file…** (`.json`), inline localised error while typing (not JSON / shape / version / missing background+text / invalid keys), "Import & apply" disabled until valid, saves under a new id and selects it. Text cleared on close. | prefs `customThemes`, `themeId` | TS:461-537; TH:1131 | Paste each bad input; import a T3 theme. |
| SET-042 | **Paper texture** switch, default off. Static noise overlay over the whole window, never takes input: opacity 0.028 multiply (light), 0.035 soft-light (dark), 160px tile, above dialogs (z 120). | prefs `paperGrain` | SV:2147-2151; CSS:424-440 | Toggle; click through overlay. |
| SET-043 | **Font** segmented: Sans (default) / Serif / Mono. Applies to messages only; code stays monospace. | prefs `fontStyle` | SV:2154-2164; PR:451, 503 | Serif; check message and code block. |
| SET-044 | **Text size** presets Compact 13 / Default 14 / Large 15.5 / Extra large 17 px; none selected for a custom size. Applied as `px/16 rem` (scales with zoom). | prefs `fontScale`, `chatFontSize` (null for presets) | SV:2165-2180; PR:287-308, 571-576 | Pick Large: `chatFontSize` null, `fontScale` "large". |
| SET-045 | Custom size field (decimal): accepts full-width digits and `,` `，` `．` as decimal point; invalid input is ignored; commit on blur/Enter; ↑/↓ step ±0.5 and apply at once; Escape discards the draft without closing anything; IME composition ignored; clamped 11–24, rounded to 0.1. A value within 0.05 of a preset is stored as that preset; otherwise `chatFontSize` is set and `fontScale` keeps its old value. | same | SV:2114-2128, 2181-2207; PR:293-308, 578-590 | `１５．５`, `30`, `8`, `12.34` → large, 24, 11, 12.3. |
| SET-046 | **Chat width** segmented: Auto (default: 60% of the page, 46rem to 60rem) / Wide 60rem / Full 100%. | prefs `chatWidth` | SV:2212-2222; PR:452 | Check column width. |
| SET-047 | Subheading **Fonts & code**. **Interface font** picker, "Default" when empty. Desktop: button opens a searchable list of installed families (loaded once, sorted by UI-language collation, de-duplicated case-insensitively, each drawn in its own face); typing a name not installed offers "Save “x”" first; "Loading installed fonts…", "Installed fonts are unavailable…", "No matching fonts". Browser: type a name. A chosen family is saved only if detected as available, else the row hint turns into "Font family not found on this device." Reset button when set. | prefs `fontSans` (≤200 chars) | SV:2062-2099, 2226-2231; FP:24-214; PR:592-597 | Pick a font; type `NoSuchFont`. |
| SET-048 | **Monospace font**: same, list filtered to monospace families, extra monospace check, warning "Font not found or is not monospace." | prefs `fontMono` | SV:2232-2238; FP:16-22, 143 | Type `Arial` → rejected. |
| SET-049 | **Wrap code & diffs** switch, default **on**. Per-block wrap buttons override locally. | prefs `codeWrap` (`!== false`) | SV:2239-2241; CSS:603-612 | Toggle with a long code line. |
| SET-050 | Command palette: "Appearance mode: Light/Dark" toggles `theme` to the opposite of what is shown; "Browse themes…" goes to Appearance; themes are searchable by name in any loaded language, by id, or words meaning "paper", with swatch dot and "Current" marker. | prefs `theme`, `themeId` | `CommandPalette.tsx:88-101, 223-233, 458-476`; TS:53 | Ctrl+K, type a theme name. |

### 1.4 Notifications

Defaults: mode `notifications`, sound `glass`, onComplete/onInput/onError true, backgroundOnly true, badgeEnabled true, badgeScope `attention`, badgeClear `on_thread_open` (PX:1085-1111, NT:4-22). All stored in cfg `notifications.*` (device core). The core keeps legacy `notificationsEnabled` in step with `mode` (`home.rs:546-554`).

| ID | Control and behaviour | Storage | Source | How to verify |
|---|---|---|---|---|
| SET-060 | remoteDevice only: **Notifications on this device** switch (Web Push). Hints by blocker: needs HTTPS; iOS needs Home Screen install; browser unsupported; blocked in browser; else explanation. Disabled while busy, without status, or blocked and not subscribed. Followed by the "host only" note if not canManage. | core push subscription per device + browser subscription | SV:2393-2437, 2490-2495; `lib/push.ts` | Paired phone over HTTPS and over LAN HTTP. |
| SET-061 | canManage here = `!remoteDevice \|\| device.manageHost`; otherwise all controls below are disabled. | — | SV:2443-2445 | Browser without management. |
| SET-062 | **Test** button: mode off → info "Notifications are currently off."; sound modes play the "done" chime (failure → error toast; sound-only success → "Test sound started."); popup modes call `app.notify` ("Verre" / "Test notification from Verre.") locally, or show "Pop-up notifications appear on the computer running Verre." on a device. | — | SV:2453-2483 | Each mode. |
| SET-063 | **Alert style** menu: Off / Popups (default) / Sound / Popups & sound. Choosing a sound mode unlocks audio. | cfg `notifications.mode` | SV:2497-2520 | Check `notificationsEnabled` follows Off. |
| SET-064 | **Alert sound** menu (only sound modes): Glass (default) / Classic / Marimba. Selecting plays a sample and keeps the menu open. | cfg `notifications.sound` | SV:2521-2546; NT:36-75 | Pick each. |
| SET-065 | **Only when thread is in background** switch (hidden when Off). Suppresses alerts for the thread on screen in a visible window. | cfg `notifications.backgroundOnly` | SV:2547-2556; ST:519-534 | Finish a turn while watching. |
| SET-066 | Subheading **Notify when** (hidden when Off): Thread finishes; Needs approval or input; Thread fails. | cfg `notifications.onComplete`, `.onInput`, `.onError` | SV:2559-2586; ST:524-534 | Toggle each and trigger. |
| SET-067 | Subheading **Taskbar & Dock badge**: **Show badge count** (shown in every alert mode, including Off). | cfg `notifications.badgeEnabled` | SV:2589-2597 | Off → badge cleared. |
| SET-068 | **Count**: Completed & input (default) / Input only (only when badge on). Sub-sessions never count; archived finished threads do not count; tone turns "input" if any thread waits; other hosts' waiting/unread are added. | cfg `notifications.badgeScope` | SV:2600-2610; NT `computeBadgeState`, `addBadge` | `lib/notifications.test.ts`. |
| SET-069 | **Clear completed**: On thread open (default) / On window focus (focus stops counting finished threads until a new one). | cfg `notifications.badgeClear` | SV:2611-2621; ST:1060-1074, 1166-1177 | Focus the window in each mode. |

Behaviour the settings control (must be ported with them):

- Popups are raised only by the local desktop page; sound plays wherever the page runs. Title = thread title; body = "Finished" / "Needs your input" / "Failed", plus " · {host}" for another host; click opens the thread (ST:524-542).
- Badge: `app.setBadge` on the embedded-core desktop; otherwise the favicon is redrawn with a count capped at "9+" (ST:1078-1083, NT:250-end).
- Chimes are synthesised, not files: sine partials with 0.01s lead, linear attack, exponential decay to level/10000; 400ms per-kind throttle; dropped if not started within 1000ms; a stalled device is discarded after 3000ms (NT:36-205). Copy the `CHIMES` table (NT:50-72) verbatim.
- Audio is unlocked on first pointer or key press (ST:1095-1097).

### 1.5 Keyboard

| ID | Control and behaviour | Storage | Source | How to verify |
|---|---|---|---|---|
| SET-080 | **Reset all** button in the title, only while any override exists. | prefs `keybindings` = `{}` | SV:2255-2266; PR:626 | Change one, reset. |
| SET-081 | **Send messages with** menu: Enter (default) / "Enter, or {mod}+Enter for multi-line messages" / "{mod}+Enter". Shift+Enter always newline; Alt+Enter never sends; mod+Enter always sends; on touch screens Enter adds a line. | prefs `sendKey` `enter`/`mod-enter-multiline`/`mod-enter` | SV:2268-2286; KB `sendsMessage` | Try each with 1 and 2 line drafts. |
| SET-082 | Subheading **Shortcuts** + hint "Click a shortcut, then press the new keys. Backspace turns it off." One row per command (table below), label translated, button shows formatted shortcut or "Off". | prefs `keybindings` `{id: shortcut}`; `""` = off; absent = default; values ≤64 chars | SV:2288-2294, 2311-2391; PR:618 | — |
| SET-083 | Recording: click toggles ("Press keys…", highlighted). Capture-phase key handler swallows everything; IME composition ignored; plain Escape cancels (except for `stop`, where it is recorded); plain Backspace/Delete turns off; modifier-only presses wait; AltGr ignored; losing focus cancels. | same | SV:2334-2357; KB `shortcutFromEvent` | Record with a non-US layout; physical key codes are used. |
| SET-084 | Validation messages under the row: "Add {mod} or Alt so the keys do not type into text." (no Ctrl/⌘/Alt, unless `stop`=Escape); "Already used by “{command}”." for another command or reserved keys: any Enter ("Sending and new lines in the message box"), mod+`=`/`-`/`0` (zoom), Alt+1–9 (jump to active). Recording the default removes the override. | — | SV:2317-2333; KB:240-270 | Bind palette to Ctrl+B. |
| SET-085 | Per-row **Reset to default** icon when not default; goes through the same validation, so it can report a conflict. | prefs | SV:2361-2373 | Give A's default to B, reset A. |
| SET-086 | `stop` row hint "Works while you type in the message box." when the binding has no modifier. | — | SV:2359 | Default shows hint. |
| SET-087 | Subheading **Built in** (fixed): "Choose an option in a request" 1–9; "Open an active thread" Alt+1–9 (⌥1–9); desktop only "Zoom in, out and reset" Ctrl+= Ctrl+− Ctrl+0 (⌘). | — | SV:2295-2305 | Browser has no zoom row. |

Commands and defaults (KB:30-103). `mod` = ⌘ on macOS, Ctrl elsewhere.

| id | Default | id | Default |
|---|---|---|---|
| palette | mod+k | quoteSelection | mod+shift+q |
| newThread | mod+n desktop, mod+shift+o browser | previousTurn | alt+shift+arrowup |
| sidebar | mod+b | nextTurn | alt+shift+arrowdown |
| previousThread | alt+arrowup | changes | mod+shift+d |
| nextThread | alt+arrowdown | rawLog | mod+shift+l |
| navBack | alt+arrowleft | focusComposer | mod+l |
| navForward | alt+arrowright | stop | escape |
| find | mod+f | voiceHold | mod+shift+m |

Grammar: lower-case tokens joined by `+` in the order `mod, ctrl (macOS only), alt, shift, key`. Keys come from the physical key: `a-z`, `0-9` (digit row and numpad), `f1-f19`, `= - [ ] \ ; ' , . / \``, `space enter escape tab backspace delete arrowup arrowdown arrowleft arrowright home end pageup pagedown`. Display: Windows/Linux `Ctrl+Alt+Shift+K`; macOS glyphs `⌃⌥⇧⌘K`; `Esc`, `↑↓←→`, `PgUp`, `Del`.

### 1.6 Agents

| ID | Control and behaviour | Storage | Source | How to verify |
|---|---|---|---|---|
| SET-090 | **Detect again** button (spinner while running) → `agents.refresh`. | — | SV:314-331 | Install an agent, click. |
| SET-091 | Note "Settings can only be changed on the computer running Verre." when not canManage. | — | SV:333 | Browser. |
| SET-092 | List de-duplicated by id. Shown first: installed, custom, or with a binary override. The rest fold under "More supported agents ({n})", open by default when nothing is primary. | mem | SV:305-312, 334-356 | Machine with no agents. |
| SET-093 | Card header: agent icon, name, short version (full as tooltip), badges "Custom ACP agent", "Disabled", and either auth badge ("via {provider}" when routed and sign-in not required; account or "Signed in"; "Sign-in required") or "Not found". Then routing line "Routing via {provider} · endpoint · local sign-in: account", path (without `\\?\`, "—" if none), agent error in red. | — | SV:394-442 | Each auth state. |
| SET-094 | **Enabled** switch, default on, disabled unless canManage. | cfg `agents.<id>.enabled` | SV:443 | Disable; agent leaves pickers. |
| SET-095 | Rate-limit bars (installed and reporting): short label ("5h", "7d"; full as tooltip), bar, "{n}% left/used" per `usageDisplay`, "resets in {time}"/"Reset", detail line; footer source · "Updated {time} ago" · "via {provider} · local account". Warning colour ≥80% used, error ≥100%. Refreshes every 30s. | — | SV:491-528; `chat/RateLimits.tsx:22-112` | Mock agents. |
| SET-096 | Sign-in block when installed and (required, or not ok and methods exist): hint, method buttons. No methods: copyable terminal command (claude, codex, kiro, devin) + "Check now". Device-code result shows message, code (copy), link, waiting spinner; re-checks on window focus. remoteDevice sees "Sign-in runs on the computer running Verre." | agent's own | SV:446-451; `components/SignIn.tsx` | Signed-out agent. |
| SET-097 | Disclosure "Binary override · Extra arguments · Extra environment" (disabled in browser/hostMode). Inside: **Binary override** (placeholder = detected path; empty = detected), **Extra arguments** (one per line, trimmed, blanks dropped), **Extra environment** (`KEY=value` per line; split at first `=`; key trimmed, value verbatim; lines without `=` or starting with `=` dropped), **Save** button. Nothing saves without it. | cfg `agents.<id>.{binaryPath,extraArgs,env}` (+`enabled`) | SV:452-486, 405-416; AD | Save, inspect `config.json`. See D-1. |
| SET-098 | Unsaved edits survive settings reloads; a field resets only when its saved text changes. | mem | AD | `agentDraft.test.tsx`. |
| SET-099 | **Custom ACP agents** heading + hint; **Add agent** (hidden while editing or read-only); "No custom agents." Row: name, "Now built in · safe to remove" when the id is taken by a built-in, command line, edit, remove (**no confirmation**). | cfg `customAcpAgents` (whole list replaced) | CA:40-103 | Add, edit, remove. |
| SET-100 | Form: **Name** (autofocus; shows `id: slug`), **Command** (placeholder `my-agent`), **Extra arguments** (prefilled `acp` for new), **Extra environment**, Cancel / Save (Enter submits). Id = slug(name) (lower-case, non `[a-z0-9]` → `-`, trimmed), fixed after creation. Save disabled unless name, command, id and no clash with built-in, listed or other custom ids ("already used"). After saving, agents are re-detected. | same | CA:9-39, 49-51, 105-155; SV:358-371 | Names "Claude", "!!!", duplicate. |

### 1.7 Voice

All settings are cfg `voice.*` on the device core. Each save patches `{voice:{…}}` then re-reads `voice.status`. Editable only when not remoteDevice and settings loaded. A change to model, language, terms, developerTerms or endpointUrl unloads the engine (`voice.rs:1871`).

| ID | Control and behaviour | Storage | Source | How to verify |
|---|---|---|---|---|
| SET-110 | Title badge "Local endpoint" when the status mode is `endpoint`; "host only" note for remoteDevice. Status refreshed on open. | — | SV:609-611, 569 | Set an endpoint. |
| SET-111 | **Local models** → Hardware acceleration row: badge "Detected ({backend})" or "Active ({backend})" once verified; colour: warning if warning text, success if verified non-CPU, info if non-CPU, else neutral. Warning text replaces the hint. | — | SV:614-639 | GPU and CPU machines. |
| SET-112 | "Speech filter update" row (local, installed, VAD missing): "Install ({size})" / "Download". | core voice files | SV:640-665 | Remove VAD file. |
| SET-113 | Placeholder row "Loading…" or model name when no model list. | — | SV:666-668 | — |
| SET-114 | One row per model: translated name/description for `qwen3-asr-1.7b`, `qwen3-asr`, `funasr-nano`, `sense-voice`, else server text; badge In use / Installed / Incomplete / Not installed; hint composes description · "Installed ({size})" or "Partial download ({size})" · download size. Buttons: installed → **Use** (not for active) and **Remove**; else **Download** (primary if active; disabled if unsupported) plus **Remove** when partial. While installing shows "{pct}%"; all buttons disabled. Downloading a non-active model then selects it. | cfg `voice.modelId` (Use); files in voice folder | SV:669-741; ST:2734-2769; `chat/VoiceButton.tsx:21-46` | Download, interrupt, remove. |
| SET-115 | Progress bar with "Downloading…/Extracting…" and bytes (or %), and status error line. | — | SV:534-557, 742-750 | — |
| SET-116 | **Recognition** → Language menu (only if the engine takes a hint): Auto (null), 中文, English, 日本語, 한국어, 粵語. | `voice.language` `zh/en/ja/ko/yue` | SV:757-761, 978-1008 | Check config after Auto. |
| SET-117 | **Developer terms** switch, default on. | `voice.developerTerms` | SV:762-769 | — |
| SET-118 | **Remove filler words** switch, default off. | `voice.removeFillers` | SV:770-777 | — |
| SET-119 | **Terms** textarea (5 rows, monospace, placeholder `Tailscale` / `克劳德 = Claude`): one per line, `heard = written` replaces; lines trimmed, blanks dropped; saves on blur; core limit 500 lines; reverts if rejected. Legacy `replacements` are folded in by the core. | `voice.terms` | SV:779-794; `voice.rs:43, 1842`; `voice/postprocess.rs:199` | Paste 501 lines → toast and revert. |
| SET-120 | **AI polishing** → mode segmented Off / Light fix / Polish with per-mode hint. Effective default: status value, else saved, else `clean` if `cleanupUrl` set, else off. Choosing non-off also saves the provider. | `voice.cleanupMode`, `voice.cleanupProvider` | SV:589-606, 795-811 | Old config with only cleanupUrl. |
| SET-121 | Engine segmented (mode ≠ off): Built-in local / Custom endpoint; default endpoint if `cleanupUrl` set else local. | `voice.cleanupProvider` | SV:812-826 | — |
| SET-122 | Local: row "Qwen3-4B Instruct (Q4_K_M)" (status name) with Installed/Incomplete/Not installed; unsupported-platform warning; Download / Remove (both for partial); progress. Model id `cleanup-qwen3-4b`. | core voice files | SV:827-911 | — |
| SET-123 | Endpoint: **Chat endpoint** (placeholder `http://127.0.0.1:11434/v1/chat/completions`; http/https, no embedded credentials) and **Model name** (`qwen3:4b`). Empty → null. | `voice.cleanupUrl`, `.cleanupModel` | SV:912-933; `voice.rs:1847-1867` | `ftp://x`, `http://u:p@x` rejected and reverted. |
| SET-124 | **Extra instructions** textarea (2 rows, proportional font) for both engines. | `voice.cleanupInstructions` | SV:935-945 | — |
| SET-125 | **Custom transcription endpoint**: **Transcription endpoint** (`http://127.0.0.1:8080/v1/audio/transcriptions`, replaces local models) and **Model name** (`whisper-1`). | `voice.endpointUrl`, `.endpointModel` | SV:950-973 | — |
| SET-126 | Text-field rule (SET-119/123/124/125): saves on blur; Enter blurs single-line fields except during IME composition; unchanged text sends nothing; external updates do not overwrite a focused field; rejected values revert if not refocused. | — | SV:1010-1083 | Type and switch section. |

### 1.8 Remote access

A remoteDevice sees only Paired devices (SET-138). Loading shows a spinner, or error + Retry.

| ID | Control and behaviour | Storage | Source | How to verify |
|---|---|---|---|---|
| SET-130 | Error box for failed actions; stale responses dropped by sequence number; controls disabled while busy. | mem | SV:1407-1470, 1525 | — |
| SET-131 | "Address for paired devices" (when enabled): address = external URL ?? Tailscale Serve URL ?? LAN URL; LAN shows plain-HTTP warning; **Stop remote access**. | core state `remote`, `lanAddress` | SV:1528-1538 | Each mode. |
| SET-132 | "Restoring remote access" row with last error and Stop. | core | SV:1539-1549 | Start with network down and resume on. |
| SET-133 | Without an address: **Tailscale** row (badge Not installed / Not running / Running) with **Start Tailscale Serve** or **Refresh status**. When not (installed, running, HTTPS ready) and local: 3-step checklist with done marks, links `https://tailscale.com/download`, `https://login.tailscale.com/admin/dns`, plus the IP hint if running without HTTPS. | `remote.set` | SV:1550-1563, 1764-1822 | Mock `?setup`. |
| SET-134 | **Local or private network**: interface menu (name · address) when more than one, else first; **Start**. | `remote.set {lan, lanAddress}` | SV:1564-1592, 1724-1762 | Multi-NIC machine. |
| SET-135 | **HTTPS reverse proxy**: URL field (placeholder `https://verre.example.com`), target `http://127.0.0.1:<port>` shown; Start disabled when blank; Enter submits; browser URL validation applies (SET-B14). | `remote.set {externalUrl}` | SV:1593-1618 | Enter `foo`. |
| SET-136 | **Resume remote access at launch** switch, default off; re-reads status after. | cfg `remoteResume` (device) | SV:1135-1155, 1620-1622 | Restart. |
| SET-137 | With an address, local only. While no address, status is re-read on window focus (≥3s apart, not while busy). **Pair a device / New code**: QR (148px, margin 4) of the pairing URL, code (large; smaller for management codes), "expires in m:ss" countdown, **Copy pairing link**, expired text; HTTPS adds the "install on phone" hint and a **Host management** disclosure with warning and **Generate management code**. A code is shown only while it matches the server's expiry. `?pairing=1` creates one automatically once. | mem/core | SV:1471-1510, 1624-1685 | Create, wait for expiry, create another from CLI. |
| SET-138 | **Paired devices**: "No devices paired yet." or rows with name, Host management / This device badges, "Last seen {time}"/"Never connected", **Revoke** (no confirmation; core also deletes that device's prefs). | core `devices` | SV:1687-1716; `server/auth.rs:1070` | Revoke. |
| SET-139 | **Other hosts** (local only): saved host rows with status badge Online / Offline / Not paired / Version mismatch (spinner while checking via `hosts.check`), address, offline message; **Open** (unless shown) or **Pairing code** (unpaired; fills the form); **Rename** inline (max 60; Enter/blur saves, Escape cancels); **Remove** with confirm dialog; warning if the host could not revoke. | core `hosts` | SV:1186-1195, 1294-1405 | Two machines. |
| SET-140 | Add-host form: hint, address (`https://host.example`; must be a bare HTTPS origin, no path/credentials/query) and pairing code; **Connect** disabled until both; success toast. | core `hosts` | SV:1202-1279 | `http://…` → error. |
| SET-141 | "Recent hosts" from older versions (not already saved): Connect (prefill) / Remove; removed after successful pairing. | prefs `recentHosts` (≤8 HTTPS origins, saved immediately) | SV:1205, 1280-1288; PR:370-390, 750 | Seed the pref. |

### 1.9 Storage

| ID | Control and behaviour | Storage | Source | How to verify |
|---|---|---|---|---|
| SET-150 | Status via `storage.status`, re-read when the connection opens; spinner or error + Retry; "host only" note for a remote client (also hostMode). | — | SV:2630-2688 | — |
| SET-151 | **Quick chats** row: path (no `\\?\`), size, hint. Actions: open folder (local and size > 0), "Use the default folder" (only custom), **Change…** (system picker on desktop, otherwise in-app folder browser). Disabled for remote client, while changing or moving. A `bad_request` shows "Choose an empty folder that Verre isn't already using." | core state `locations.quickChats` via `storage.set{kind:"quick_chats",path?}` | SV:2660-2704, 2784-2840 | Choose a non-empty folder. |
| SET-152 | **Earlier quick chats** rows for former folders with size > 0 (open only). | `locations.earlierQuickChats` | SV:2705-2709 | Change twice with a chat in between. |
| SET-153 | **Voice models** row, same actions; while moving shows "Moving…" bar with bytes. | `locations.voice` (`kind:"voice"`) | SV:2710-2721 | Move with a model installed. |
| SET-154 | **Verre data** row with breakdown: Search index (hint), Diagnostics (hint + **Clear**, hidden for remote), Draft images (hint), Window cache, Settings and other. | `storage.clearDiagnostics` | SV:2722-2757, 2776-2782 | Clear and re-read sizes. |
| SET-155 | Alert when the search index failed to open, with the error. | — | SV:2759-2763 | Corrupt index. |

### 1.10 About

| ID | Control and behaviour | Storage | Source | How to verify |
|---|---|---|---|---|
| SET-160 | **Version**, **Machine** (hostname · platform), **Protocol** `v{n}` of this computer. hostMode adds a group with the host's version · hostname · platform and its own update rows. | — | SV:2842-2876 | — |
| SET-161 | **Updates** row. Status: error / Restarting / Installing / "Downloading update… {p}%" / "Check GitHub Releases…" / up to date / "v{x} available" (+ "cannot replace itself" or "needs host management"). **Check for updates**; **Install & restart** if auto-installable, else **Open release** (not offered for a remote machine that cannot auto-install). Progress bar while downloading. | — | SV:2878-2924; UP:44-97 | Mock `?update`. |
| SET-162 | "What's new in v{x}" with release notes rendered as Markdown (scroll after 18rem; no file links) and "View on GitHub". | — | SV:2925-2946 | — |
| SET-163 | **Update automatically** switch (only if `selfUpdate` and allowed to manage). Default off. | cfg `autoUpdate` of that machine | SV:2947-2959; UP:116-132 | Toggle on device and host. |
| SET-164 | Confirm dialog when install is refused for running work: "Stop running work and update?" → **Stop & update** (`force`). | — | SV:2960-2979; UP:99-114 | Install during a turn. |
| SET-165 | Background check: 4.5s after a machine is ready, then every 6h (30 min after failure); paired devices never auto-check; one toast per new version for this computer unless auto-update handles it. | mem | UP:30-77 | `updates.test.ts`. |

### 1.11 Preferences changed outside Settings (same blob; must carry over)

| ID | Control and behaviour (default, range) | Storage | Source | How to verify |
|---|---|---|---|---|
| SET-170 | Sidebar collapsed (false): toggle button, mod+b, or dragging it shut. | prefs `sidebarCollapsed` | PR:703; `Shell.tsx:326` | Collapse, restart. |
| SET-171 | Sidebar width (256, 200–420): drag; double-click resets. | prefs `sidebarWidth` | PR:313-319, 631; `Shell.tsx:329, 364` | Drag past both limits. |
| SET-172 | Right drawer width (480, 340–960): drag; double-click resets. | prefs `drawerWidth` | PR:329-334; `RightDrawer.tsx:54, 91` | Drag past both limits. |
| SET-173 | Zoom (1, 0.8–1.5, rounded to 0.01, steps 0.1), desktop only: Ctrl/⌘ with `=`/`+`, `-`/`_`, `0`. | prefs `uiZoom` | PR:321-327, 640; `Shell.tsx:253-269` | Zoom, restart. |
| SET-174 | Sidebar scope (all), saved immediately: sidebar filter menu. | prefs `sidebarScope` `all`/`verre` | PR:708 | Choose Verre only, restart. |
| SET-175 | Sidebar filters (all empty/false), saved immediately. Sources: `verre desktop cli exec ide cloud unknown`. | prefs `filters {agentIds,sources,showArchived,showHidden,showInternal}` | PR:83-96; ST:2594 | Set each, restart. |
| SET-176 | Expanded projects and open sidebar groups. | prefs `projectExpanded {path: bool}`, `sidebarGroupsOpen {group: bool}` | ST:2554; PR:718 | Collapse, restart. |
| SET-177 | Last agent and project, preselected in New thread. | prefs `lastAgent`, `lastProject` | `NewThread.tsx:413` | Send, open New thread. |
| SET-178 | Remembered composer options per agent. cwd key: `\\?\` and trailing slashes stripped, lower-cased. | prefs `agentOptions[agentId] {model, options, byModel[model], danger, dangerByProject[cwd]}` | PR:100-106, 753-859 | Change model and effort, reopen. |
| SET-179 | Finished threads not yet viewed. | prefs `unreadCompleted {threadId: true}` | PR:647-653 | Finish in background, restart. |
| SET-180 | Background of the saved palette, written automatically; the desktop shell paints the native window with it. | prefs `themeBg` `#rrggbb` | PR:508-517; `service.rs:2663-2679` | Change theme, inspect `state.json`, restart. |

### 1.12 Preference persistence rules

| ID | Control and behaviour | Storage | Source | How to verify |
|---|---|---|---|---|
| SET-190 | Writes are debounced 300ms (immediate for scope, filters, recentHosts, agentOptions) and flushed on unload/hide and on reconnect. | prefs | PR:231-285; ST:897-898 | Change a pref and quit at once. |
| SET-191 | `prefs.set` replaces the whole blob. The client keeps the loaded object and merges patches into it, so **keys it does not know survive**. | prefs | CP:14-33 | Add a dummy key in `state.json`, change a setting, check it remains. |
| SET-192 | On connect: local cache, overridden by the core value, overridden by unsent local changes. If the core has nothing, the cache is uploaded. | prefs + web cache | PR:261-277 | Start with an empty `prefs.local`. |
| SET-193 | hostMode splits the blob: `agentOptions, filters, lastAgent, lastProject, projectExpanded, sidebarGroupsOpen, unreadCompleted` live on the host's core; the rest on this computer's core. | prefs on two cores | PR:172-189; ST:1019-1027 | Change theme and a filter in hostMode; inspect both files. |
| SET-194 | Invalid stored values fall back to the default when read; the raw value stays in the blob until that key is written. | prefs | PR:358-447 | Write `"chatWidth":"huge"`; UI shows Standard. |

Browser-only data (lost when the WebView goes away): `verre:prefs` cache, `verre:boot-bg`, `verre:boot-mode`, paired-device `verre:session`/`verre:remote-session`, browser `verre:drafts` and `verre:last-thread` (the embedded-core desktop moves these two to `~/.verre/desktop-recovery.json`, ST:316-350), `verre:nav-max`, question progress (`chat/questionProgress.ts`). Per-host copies use a `:<hostId>` suffix and are deleted when a host is removed (`state/hosts.ts:184-195`). No setting exists only in browser storage.

## 2. Theming

### 2.1 Built-in themes (TH:285-815)

`default` is the default id. Name key is `theme.name.<key>`.

| id | Name (key) | Category | Light canvas / accent | Dark canvas / accent |
|---|---|---|---|---|
| paper | Warm Paper (paper) | paper | `#faf7f0` / `#c96442` | `#1c1917` / `#dc7b58` |
| parchment | Parchment (parchment) | paper | `#f5edd8` / `#a86220` | `#1f1b14` / `#dfa04b` |
| solarized | Solarized (solarized) | paper | `#fdf6e3` / `#268bd2` | `#002b36` / `#2aa198` |
| rose-pine | Rosé Pine (rosePine) | paper | `#faf4ed` / `#b4637a` | `#232136` / `#ea9a97` |
| default | Default (default) | t3 | `#fcfcfc` / `oklch(.488 .217 264)` | `#000000` / `oklch(.571 .21 264)` |
| t3-chat | T3 Chat (t3Chat) | t3 | `#fbf6fb` / oklch | `#1d1822` / oklch |
| grove | Grove (grove) | t3 | `#f4f7f5` / oklch | `#1c2621` / oklch |
| ocean | Ocean (ocean) | t3 | `#f5f7fa` / oklch | `#18212b` / oklch |
| ember | Ember (ember) | t3 | `#f9f6f3` / oklch | `#241d18` / oklch |
| iris | Iris (iris) | t3 | `#f7f6fa` / oklch | `#1c1829` / oklch |

Port the token literals from TH verbatim. `index.html` repeats the canvas colours for the pre-paint script.

**Important:** when `default` is active, no token is written; the app renders the stylesheet values of 2.3, which differ from the `default` table in TH (the TH table only draws the gallery card and seeds "Customize").

### 2.2 Token names (44 roles + `bgHex`) and derivation (TH:127-256)

Fill rule for a missing role (`mix(a,p,b)` = `color-mix(in srgb, a p%, b)`; values are light/dark).

| Role → CSS variable(s) | Derived when absent |
|---|---|
| background → `--background` | required |
| foreground → `--foreground`, `--card-foreground`, `--popover-foreground` | required |
| primary → `--primary` | required (import default `#2563eb` / `#6b8cff`) |
| sidebar → `--sidebar` | mix(fg,2.5/3,bg) |
| card → `--card` | mix(`#ffffff`,60,bg) / mix(fg,4,bg) |
| surfaceRaised → `--surface-raised` | card |
| popover → `--popover` | surfaceRaised |
| mutedForeground → `--muted-foreground`, `--placeholder`, `--secondary-label`, `--icon-muted` | mix(fg,62/64,bg) |
| primaryForeground → `--primary-foreground` | accent luminance > 0.36 → dark text (bg if hex else `#111111`), else `#ffffff`; non-hex accent: white / dark text by mode |
| secondary, secondaryForeground → `--secondary`, `--secondary-foreground` | mix(fg,5/6,bg); fg |
| muted → `--muted` | mix(fg,4/5,bg) |
| accent, accentForeground → `--accent`, `--accent-foreground` | mix(fg,7/9,bg); fg |
| border → `--border` | mix(fg,12/13,bg) |
| input → `--input` | mix(fg,18/19,bg) |
| ring → `--ring` | primary |
| messageSurface, messageForeground → `--message-surface`, `--message-foreground` | mix(fg,8/10,bg); fg |
| messageAction, messageActionForeground, messageActionHover → `--message-action`, `-foreground`, `-hover` | primary; primaryForeground; mix(primary,90,bg) |
| codeBackground → `--code-background` | mix(card,70,bg) |
| sidebarForeground, sidebarMutedForeground → `--sidebar-foreground`, `--sidebar-muted-foreground` | fg; mutedForeground |
| sidebarRowHover → `--sidebar-row-hover` | mix(fg,6/7,sidebar) |
| sidebarRowActive → `--sidebar-row-active` | mix(`#ffffff`,70,sidebar) / mix(fg,11,sidebar) |
| sidebarBorder → `--sidebar-border` | explicit border, else mix(fg,10/11,sidebar) |
| scrollbarThumb, scrollbarThumbHover → `--app-scrollbar-thumb`, `-hover` | mix(fg,18/26,transparent); mix(fg,30/38,transparent) |
| error → `--error`, `--destructive`; errorForeground → `--error-foreground`, `--destructive-foreground`; errorSurface | not derived (stylesheet) |
| warning, warningForeground, warningSurface, info, infoForeground, success, successForeground | not derived (stylesheet) |
| diffAddition, diffDeletion, diffAdditionForeground, diffDeletionForeground → `--diff-*` | not derived (stylesheet) |

`bgHex` = lower-cased hex background, else `#fafafa`/`#111111`; custom themes use the resolved hex of the final background. It feeds `themeBg` and the browser `theme-color`.

Seeds (custom theme editable set): `background, sidebar, primary, foreground, card, messageSurface`.

SEED_DEPENDENTS (overrides dropped when a seed changes): background → secondary, muted, accent, border, input, codeBackground, scrollbarThumb, scrollbarThumbHover, messageActionHover. sidebar → sidebarRowHover, sidebarRowActive, sidebarBorder. primary → primaryForeground, ring, messageAction, messageActionForeground, messageActionHover. foreground → mutedForeground, secondaryForeground, accentForeground, messageForeground, sidebarForeground, sidebarMutedForeground, border, input, secondary, muted, accent, scrollbarThumb, scrollbarThumbHover. card → surfaceRaised, popover, codeBackground. messageSurface → none.

### 2.3 Stylesheet base tokens (CSS:189-270)

Tailwind values were read from `tailwindcss/theme.css` in the main checkout's `node_modules` (the worktree has none): zinc-50 `oklch(98.5% 0 none)`, 100 `(96.7% .001 286.375)`, 200 `(92% .004 286.32)`, 300 `(87.1% .006 286.286)`, 500 `(55.2% .016 285.938)`, 800 `(27.4% .006 286.033)`, 900 `(21% .006 285.885)`; neutral-100 `(97% 0 none)`, 400 `(70.8% 0 none)`, 950 `(14.5% 0 none)`; red-400 `(70.4% .191 22.216)`, 500 `(63.7% .237 25.331)`, 700 `(50.5% .213 27.518)`; blue-400 `(70.7% .165 254.624)`, 500 `(62.3% .214 259.815)`, 700 `(48.8% .243 264.376)`; emerald-400 `(76.5% .177 163.223)`, 500 `(69.6% .17 162.48)`, 700 `(50.8% .118 165.612)`; amber-400 `(82.8% .189 84.429)`, 500 `(76.9% .188 70.08)`, 700 `(55.5% .163 48.998)`. `zinc-25` = `oklch(99.2% 0 0)` (CSS:156).

| Variable | Light | Dark |
|---|---|---|
| background | zinc-25 | `#000` |
| foreground, card-fg, popover-fg | zinc-900 | neutral-100 |
| card, popover, surface-raised | white | mix(neutral-950,97,white) |
| primary / primary-foreground | `oklch(0.488 0.217 264)` / white | `oklch(0.571 0.21 264)` / white |
| secondary, muted | zinc-50 | `rgb(255 255 255 / 3%)` |
| secondary-foreground | zinc-800 | neutral-100 |
| muted-foreground (placeholder, icon-muted follow) | zinc-500 | neutral-400 |
| secondary-label | muted-foreground | `#8f8f8f` |
| accent / accent-foreground | zinc-100 / zinc-900 | `rgb(255 255 255 / 6%)` / neutral-100 |
| message-surface | mix(zinc-200,55,zinc-100) | mix(neutral-950,88,white) |
| message-fg, action, action-fg, action-hover | foreground, primary, primary-fg, mix(primary,90,background) | same rules |
| border / input / ring | zinc-200 / zinc-300 / primary | `rgb(255 255 255 / 8%)` / `11%` / primary |
| error / error-foreground / error-surface | red-500 / red-700 / mix(error,8,transparent) | mix(red-500,90,white) / red-400 / mix(error,16,transparent) |
| info / info-fg | blue-500 / blue-700 | blue-500 / blue-400 |
| success / success-fg | emerald-500 / emerald-700 | emerald-500 / emerald-400 |
| warning / warning-fg / warning-surface | amber-500 / amber-700 / 8% mix | amber-500 / amber-400 / 16% mix |
| diff-addition / deletion | emerald-500 12% / red-500 10% over transparent | 14% / 14% |
| diff-addition-fg / deletion-fg | emerald-700 / red-700 | emerald-400 / red-400 |
| sidebar / sidebar-fg / sidebar-muted-fg | zinc-50 / foreground / muted-fg | card / `#f1f3f7` / `#a3a3a3` |
| sidebar-row-hover / active / border | mix(zinc-200,45,transparent) / white / border | white 6% / white 9% / border |
| code-background | mix(card,90,background) | same rule |
| scrollbar thumb / hover | `rgb(217 217 217)` / `rgb(191 191 191)` | white 36% / 45% |

Layout tokens not set by themes (CSS:16-70, 110-180): radius 0.5rem (sm −4px, md −2px, xl +4px, 2xl +8px), control-radius 0.5rem, scrollbar 6px (thumb radius 3px), glass blur 12/16px, opacity 80%, saturation 1.14/1.08, topbar 48px (macOS overlay 48/zoom, traffic-light inset 90/zoom), sidebar 256px, chat width 46rem, code size 0.9em, gutter 0.75rem (1.25rem ≥ sm), composer outline fg 8%/6%, highlight none/fg 3%, text-2xs 0.6875rem, text-3xs 0.625rem, drawer easing `cubic-bezier(.32,.72,0,1)`. Syntax-highlight colours are fixed per mode and not themeable (CSS:690-780); find highlights derive from `--warning`.

### 2.4 Custom theme format (stored and exported)

```jsonc
// prefs.customThemes[]                     // export adds "version":1,"format":"verre-theme" and omits "id"
{ "id": "custom-…", "name": "…", "appearance": "light" | "dark" | "both",
  "light": { "background","sidebar","primary","foreground","card","messageSurface" },
  "dark":  { … },
  "overrides": { "light": { "<role>": "<css colour>" }, "dark": { … } } }
```

- Export (TH:941-954): 2-space pretty JSON; key order version, format, name, appearance, light, dark, overrides; only modes matching the appearance; `bgHex` removed; empty overrides omitted.
- A missing mode's seed falls back to the other mode, then to the `default` theme (TH:839-842).
- Import, Verre form (TH:1099-1129): `light`, `dark`, optional `seed` (applies to `appearance`, default light), `overrides`; unknown keys ignored; `format` is not checked.
- Import, T3 Code ThemeFile v1 (TH:956-1097), chosen when `colors` or `variants` exists: `variants.light/dark` either `{colors:{…}}` or a flat object; a variant with its own background stands alone, otherwise it overlays `colors`; a mode needs background and text; declared single appearance drops the other; with no appearance and no variants only one mode is kept (dark if canvas luminance < 0.2). Non-seed colours become overrides. Raw `css` ignored.
- T3 key map: canvas/background→background; sidebar; surface/card→card; surfaceRaised; surfaceOverlay/popover→popover; text/foreground; textMuted/mutedForeground; accent/primary→primary; accentForeground/primaryForeground; secondary; secondaryForeground; muted; hover→accent; border; input; ring/focusRing; messageSurface; messageForeground/messageText; codeBackground; sidebar{Foreground,MutedForeground,RowHover,RowActive,Border}; danger/destructive/error→error; warning; success; info. Any Verre role name is also accepted.
- `version` other than 1 (when present) is rejected. Name trimmed to 60, default "Imported theme". Invalid colours are dropped silently if the theme still parses; otherwise error `invalid:<up to 6 keys>`.
- Colour safety (TH:929-939): trimmed, non-empty, ≤120 chars, none of `var( url( attr( env( expression( image( calc(` and none of `; { } < > " ' \ @ !`, then accepted by `CSS.supports("color", v)`.
- Hex resolution (TH:901-927): `#rgb`/`#rrggbb` direct; anything else is painted over white and read back.
- Contrast: WCAG relative luminance with threshold 0.03928.

### 2.5 Fonts (FN)

- Sans stack: `"Inter Variable", -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, "Microsoft YaHei UI", "PingFang SC", sans-serif` (Inter Variable is bundled; features `cv11`, `ss01`).
- Mono stack: `"SF Mono", "SFMono-Regular", Menlo, Consolas, "Cascadia Mono", "Liberation Mono", "Microsoft YaHei UI", "PingFang SC", monospace` (ligatures off).
- Serif stack: `"Iowan Old Style", "Georgia", "Noto Serif SC", "Songti SC", "STSong", serif`.
- A custom value may be a comma list; each name is trimmed, rejected if it has control characters or `; { }`, quoted unless already quoted or a plain identifier, then placed before the default stack. Serif has no override.
- Available = any width difference for `mmmmmmmmMMWli1O0@# fjord` against monospace/serif/sans-serif baselines (generic names always pass). Monospace = equal advances of `i M W 0 @ .` at weights 400 and 700 (tolerance 0.05px at 32px).
- Installed families already come from Rust: `apps/desktop/src-tauri/src/fonts.rs` (DirectWrite, CoreText, fc-list).

### 2.6 Must stay compatible so existing preferences carry over

1. Blob location and device keys: `state.json` → `prefs.local` and `prefs.<deviceId>`; settings in `config.json`. Keep camelCase field names and snake_case enum values.
2. Preserve unknown prefs keys on write (`#[serde(flatten)]` catch-all), because `prefs.set` replaces everything.
3. Theme ids (2.1), custom theme shape and colour strings stored verbatim.
4. The colour parser must accept what the browser accepted: hex 3/4/6/8, named colours, `transparent`, `rgb[a]`, `hsl[a]`, `hwb`, `lab`, `lch`, `oklab`, `oklch` (with `none` and `/ alpha`), `color()`, `color-mix()`, `light-dark()`, system colours. A narrower parser drops colours or whole themes when sanitising, and the next theme save or delete writes that loss to disk. Keep unparsed entries untouched.
5. Keep writing `themeBg` as `#rrggbb`; the shell ignores anything else.
6. `fontScale`/`chatFontSize` pairing (SET-044/045).
7. Keybinding strings and command ids (1.5); `""` means off.
8. Language codes `system en zh zh-Hant ja ko es de fr`; the core allow-lists exactly these.
9. Same defaults for absent keys, including the three that default to on: `codeWrap`, `hideDisabledAgentHistory`, `composerShowLimits`/`composerShowContext`.
10. `settings.update` is a merge patch: send only changed keys; `null` removes a key (that is how Auto language/editor and empty URLs are saved).

## 3. Translations

- 8 locales: `en` (source), `zh`, `zh-Hant`, `ja`, `ko`, `es`, `de`, `fr`, in `apps/web/src/i18n/<code>.ts`.
- **962 keys in each**, flat dotted keys, one `"key": "value",` per line. Largest groups: settings 231, voice 74, composer 64, theme 63, option 62, thread 59, sidebar 56.
- Interpolation: `{name}` with `name` matching `\w+`, replaced globally; a placeholder with no supplied value stays literal; no escaping syntax, no nesting, no ICU. 122 keys have placeholders.
- Plurals: no plural engine. Seven paired keys `group.{worked,read,edited,ran,web,failed,completed}One` / without `One`; `n === 1` picks `One` (`chat/Timeline.tsx:354`). Every other counted string has one form.
- Fallback: missing dictionary or key → English. Locales load lazily; a failed load is retried on `online`.
- Language choice: explicit preference, else first entry of `navigator.languages` that normalises, else `en`. Normalisation (PR:37-56): strip `.`/`@` suffix, `_`→`-`, lower-case; `zh` with `hant|tw|hk|mo` → `zh-Hant`, with `hans|cn|sg` or nothing → `zh` (stop at a single-letter subtag); `en ja ko es de fr` by primary subtag; else none.
- `check-i18n.mjs` enforces: no duplicate keys, no empty values, same key set as `en`, same placeholder set per key.
- Dynamic key families (need a runtime lookup): `settings.<section>`, `settings.editor.*`, `settings.sendKey.*`, `settings.notificationsMode.*`, `settings.notificationsSound.*`, `voice.model.<id>[.desc]`, `voice.cleanupMode.<m>.hint`, `theme.{name,role,accent,error}.*`, `changes.status.*`, `source.*`, `raw.dir.*`, `drawer.link.*`, `item.stop.*`.
- `option.*` is looked up **by English text**: agent option names are matched after lower-casing, removing `'`/`’`, and collapsing `-_` and spaces; translation is used only if it differs from the original ignoring case (`chat/optionChoices.ts:45-57`).
- Command palette matches theme names across every loaded language (I18:82).
- No literal reference in non-test UI code: `settings.usageDisplay`, `settings.showInternal`, `settings.showInternalHint`, `settings.sidebarScope`, `settings.sidebarScopeHint`, `sidebar.scopeAll`, `sidebar.scopeVerre`.
- Deliberately outside the catalogue: language and voice-language self-names, product and model names, field placeholders, `px`, `id:`, `B/KB/MB/GB` (`.` decimal in every locale), `s/m/h` durations, key names, and all text coming from the core or agents (errors, warnings, limit labels).
- Locale-dependent formatting outside the catalogue: dates older than 30 days and clock times use the UI language (`lib/format.ts:4-45`); font list collation uses it; chart numbers use the OS default.
- Rust already holds partial copies: tray strings (`apps/desktop/src-tauri/src/lib.rs:810-821`), locale normalisation (`lib.rs:680`), language allow-list (`service.rs:2654`).

### Proposed sharing approach (one catalogue, no second copy)

1. Convert each locale to JSON, `apps/web/src/i18n/<code>.json`, same keys in the same order (the `.ts` files contain no comments, so nothing is lost but blank lines). React keeps typed keys with `import en from "./en.json"; type MessageKey = keyof typeof en` and keeps lazy `import("./zh.json")`.
2. Add a small crate `verre-i18n` whose `build.rs` reads those JSON files (`serde_json` as a build dependency only) and emits `enum Key`, one `[&str; N]` table per locale, `Key::from_id(&str)` for the dynamic families, and fails the build on the same conditions as `check-i18n.mjs`. Runtime: `t(locale, key)` and a `{name}` substitution with the rules above.
3. Move the tray labels into the catalogue (`tray.open`, `tray.quit`) and make `verre-i18n` own locale normalisation.
4. Update `check-i18n.mjs` to read JSON (or delete it once the build script is in CI).

Generating Rust from the existing `.ts` files would need a second parser of TypeScript literals, so JSON as the single source is preferred.

## 4. Provided for free by the browser

The native UI has to implement or choose a replacement for each.

| ID | Behaviour | Relied on by | How to verify natively |
|---|---|---|---|
| SET-B01 | CSS colour syntax parsing and validation (`CSS.supports`) | theme import, sanitiser, editor | Round-trip a theme using each syntax in 2.6(4). |
| SET-B02 | Any colour → opaque `#rrggbb` (canvas, over white) | editor swatches, seeds, contrast, `themeBg` | Compare hex for all built-in tokens. |
| SET-B03 | Rendering `oklch`, `color-mix`, alpha compositing, gamut handling; `color-scheme` for native widgets | all tokens | Pixel-compare each theme and mode. |
| SET-B04 | Live OS light/dark notification; browser `theme-color` | System mode | Flip OS theme while running. |
| SET-B05 | System colour picker (`input type=color`) | theme editor | Pick a colour. |
| SET-B06 | System file-open dialog and text read | theme import | Import a file; re-pick the same file. |
| SET-B07 | Clipboard write, with legacy fallback that works inside dialogs | export, copy code/link/command | Copy from a dialog. |
| SET-B08 | Font fallback chains and `lang`-dependent Han glyph selection (zh, zh-Hant, ja), language menu items in their own glyphs | every text | Show the same Han characters in zh, zh-Hant, ja. |
| SET-B09 | Font measurement for availability/monospace; each list entry rendered in its face | font picker | SET-047/048 cases. |
| SET-B10 | Text shaping: bundled Inter with OpenType features, antialiasing, tabular numbers, ligatures off in code, CJK line breaking, bidi | all | Screenshot comparison. |
| SET-B11 | `Intl` collation and date/number formatting; `navigator.languages` | font list, times, System language | Compare outputs per locale. |
| SET-B12 | IME composition, spellcheck on/off, autocapitalise/autocomplete off | all text fields, shortcut recorder, size field | Type Chinese/Japanese; Enter to confirm composition must not commit. |
| SET-B13 | Text editing: caret, selection, undo/redo, context menu, paste, placeholder, `maxLength`, multiline scrolling | inputs and textareas | Manual matrix. |
| SET-B14 | Typed inputs: number steppers/arrow keys, decimal keyboard, and **URL validation bubble that blocks form submit** | idle release, activity days, size, proxy URL, host address | Submit `foo` as a URL. |
| SET-B15 | Enter submits a form | add host, proxy URL, custom agent, import, folder path | Press Enter in each. |
| SET-B16 | Tab order, focus rings, autofocus, disabled controls skipped; dialog focus trap, Escape, focus restore; menu/combobox arrow keys, typeahead, collision-aware popup placement (Base UI). Segmented controls additionally implement radio-group arrows/Home/End (`ui/segmented.tsx`) | all controls | Keyboard-only walkthrough. |
| SET-B17 | Accessibility tree: roles, labels, checked/expanded/current, live alert/status regions; `title` tooltips | all | Screen reader pass. |
| SET-B18 | Responsive layout: 32rem container rule, sm/md breakpoints, overflow and momentum scrolling, custom scrollbars, ellipsis, `break-all`/`anywhere` wrapping, balanced hint text | every section | 360px, 500px, 800px widths, longest locale (de/fr). |
| SET-B19 | Transitions, spinners, progress animation, transition suppression on mode switch | controls, theme switch | Switch mode, no cross-fade flash. |
| SET-B20 | Backdrop blur/saturate glass; SVG fractal-noise grain with blend modes | menus, dialogs, paper texture | Visual comparison. |
| SET-B21 | Whole-UI zoom (webview zoom; rem scaling; pinch in browser) | `uiZoom`, chat size | SET-173 range. |
| SET-B22 | External links open in the system browser | Tailscale, release page, sign-in URL | Click each. |
| SET-B23 | Selectable content text (paths, codes, addresses, versions) while chrome is not selectable; pointer cursors | settings rows | Drag-select the pairing code. |
| SET-B24 | No-flash startup (pre-paint script + `verre:boot-bg/mode`) and flush on close | theme, prefs | Cold start on a dark forced theme; change a pref and quit at once. |
| SET-B25 | URL routing with history, `?theme ?palette ?lang ?pairing` overrides | navigation, screenshots, pairing | Decide which to keep. |
| SET-B26 | Web Audio synthesis and autoplay unlock | chimes | Hear each sound and kind. |
| SET-B27 | Service worker, Push, Notification APIs | paired devices only | Unchanged if the web client stays for devices. |
| SET-B28 | Knowing whether a dialog/menu is open (DOM query) so global shortcuts stay quiet | keyboard handling | Press shortcuts with a menu open. |

## 5. Current defects and test gaps (found by reading; not run)

| ID | Finding |
|---|---|
| D-1 | **Removing an agent environment variable does not persist.** The card saves `env` as a full map (SV:411), but `settings.update` merges objects key by key (`home.rs:902-919`), so deleted keys stay. Custom agents are unaffected (the array is replaced). The port should send `null` for removed keys. |
| D-2 | KB:261 has `/^fd+$/` (probably meant `/^f\d+$/`), so a bare F1–F19 cannot be bound and shows "Add Ctrl or Alt". Decide before porting. |
| D-3 | SET-013 does not commit on Enter, unlike the other number fields. |

Existing coverage relevant to this area: `settings/agentDraft.test.tsx`, `lib/notifications.test.ts`, `lib/notificationAudio.test.ts`, `lib/format.test.ts`, `chat/turnMeta.test.ts` (`optionText`), `state/updates.test.ts`; in Rust, `management_never_accepts_launch_configuration`, voice settings validation, settings default tests in PX, window theme test in `service.rs`, tray label test in the desktop shell. **No tests** exist for `themes.ts`, `prefs.ts`, `keyboard.ts`, `fonts.ts` or `i18n/index.ts`; write golden fixtures for theme parsing/sanitising/token derivation, prefs load defaults and clamps, and shortcut validation before porting them.

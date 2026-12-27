# Desktop shell, updates, core optimizations and tests

Inventory for replacing the Tauri + WebView desktop app with a native Rust UI.

- Base: worktree at `9633b22` (v0.8.9). `crates/verre-core/src/voice.rs` had uncommitted changes by someone else, so its line numbers may drift.
- Method: source reading. Nothing was built or run, so no behaviour below is confirmed by execution.
- Third-party behaviour comes from the vendored crates (`tauri-plugin-updater` 2.14.1, `tauri-plugin-single-instance` 2.5.5, `tauri-plugin-notification` 2.8.1, `tauri-utils` 2.10.4, `auto-launch` 0.6.0, `tray-icon` 0.25.1) and from the NSIS template of Tauri CLI 2.12.6 on GitHub (the version `release.yml` uses).
- Measured facts: the live 0.8.9 `latest.json`, and one existing Windows install (registry, Authenticode).

Path shorthands: `T/` = `apps/desktop/src-tauri/`, `W/` = `apps/web/src/`, `C/` = `crates/verre-core/src/`.

## 0. Upgrade risks, largest first

1. **Installed Tauri apps perform the upgrade, with a fixed contract.** On Windows any PE file in `latest.json` is treated as an NSIS installer and run with `/P /UPDATE /R /ARGS …`, after which the old process exits. A bare native `.exe` would start from `%TEMP%` as an app and leave the old install in place. Auto-update records the version as tried (`C/updater.rs:537-587`) and does not retry it. macOS accepts only `.app.tar.gz`. Linux writes the downloaded bytes over the `.AppImage`.
2. **The minisign key is compiled into every installed copy** (`T/src/updater.rs:23`). A release signed with another key is rejected by all of them.
3. **One bad `latest.json` entry breaks updates everywhere.** Every `platforms` entry needs both `url` and `signature`, or the whole manifest fails to parse (vendored `updater.rs:80-103`; `C/self_update.rs:36-48`).
4. **Renaming `verre-desktop` breaks things.** Autostart entries point at it, `--new-instance` detection keys on it (`T/src/lib.rs:216-239`; any other name disables single instance), and the macOS restart fallback re-executes it.
5. **Downgrade can stop the old app from starting.** A new enum value in `config.json` or `state.json` fails `Home::open` (`C/home.rs:221-256`) and shows the error window.

## 1. Shell behaviour

| ID | Shell behaviour | Source file:line | How to verify |
|---|---|---|---|
| DESK-001 | Binary `verre-desktop` (lib `verre_desktop_lib`). Release builds use the Windows GUI subsystem. A failed `run()` prints to stderr and exits 1. | `T/src/main.rs:1-11`; `T/Cargo.toml:1-12` | Start from a terminal; on Windows no console appears. |
| DESK-002 | Single instance: a second launch unminimizes, shows and focuses the first window, unless its args contain `--autostart`. IPC names (no `semver` feature): Windows mutex `io.github.eveningstudy.verre-sim`, window class `…-sic`, window `…-siw`, `WM_COPYDATA` `dwData=1543`, payload `cwd\0argv0\0…`; macOS socket `/tmp/io_github_eveningstudy_verre_si.sock`, payload `cwd\0\0argv joined by \0`; Linux D-Bus name `io.github.eveningstudy.verre.SingleInstance`, interface `org.SingleInstance.DBus`, method `ExecuteCallback(argv, cwd)`. A native app should speak the same protocol so old and new builds find each other. | `T/src/lib.rs:94-103`; vendored `platform_impl/{windows.rs:77-215, macos.rs:63-135, linux.rs:36-115}` | Launch twice; minimize first, launch again. Launch old Tauri build, then native, and the reverse. |
| DESK-003 | Side-by-side instances: `--new-instance`, `VERRE_MULTI_INSTANCE` (non-empty and not `0`), or an executable stem other than `verre-desktop` (case-insensitive) turns single instance off. Tag is `pid-<pid>` or the sanitized stem. Window title and tray "Open" label get ` (<tag minus verre-/verre-desktop- prefix>)`. On Windows/Linux the WebView profile is `webview-instances/<tag>`. | `T/src/lib.rs:94-103, 203-251, 537-544` | Test `instance_tags_and_titles_distinguish_parallel_builds`; run a copy renamed `verre-dev`. |
| DESK-004 | One core per data folder: `core.lock` (LockFileEx / flock). A second owner gets "Verre is already using …" in the error window. | `C/home.rs:724-850` | Test `data_directory_has_one_owner_until_closed`; run `--new-instance` without another `VERRE_HOME`. |
| DESK-005 | Windows/Linux, main instance only: on a background thread, delete `webview-instances/<tag>` profiles untouched for 14 days, skipping ones whose `EBWebView/lockfile` cannot be removed. | `T/src/lib.rs:131-137, 495-535` | Test `unused_window_profiles_go_after_two_weeks`. |
| DESK-006 | Embedded core: `Home::discover` (`VERRE_HOME` or `~/.verre`), settings, registry, `Server::bind` on loopback (`settings.port`, else 47600 or next free). The window loads `http://127.0.0.1:<port>/#token=<local token>`. Binding also writes `state.port` and consumes the update restart marker. The server must stay in a native build for phones, browsers and `verre pair`. | `T/src/core.rs:42-85`; `C/server.rs:98-141` | `verre-cli/tests/serve.rs` covers the server; AppImage smoke covers the embedded case. |
| DESK-007 | Dev mode `VERRE_DESKTOP_URL` (http/https only): no embedded core, so no close-to-tray, placement, badge, notifications, live tray language, updater or background settings. | `T/src/core.rs:43-59`; `T/src/lib.rs:255-258, 301-305` | `VERRE_DESKTOP_URL=http://127.0.0.1:8080`; close the window and the app exits. |
| DESK-008 | Exit: `ExitRequested` is prevented once, the server is asked to stop, the shell waits at most 3 s, then exits with the same code. The server itself allows 5 s for `core.shutdown()`. Job Object / process group reap agent processes. | `T/src/lib.rs:186-197`; `T/src/core.rs:8-19`; `C/server.rs:186-212` | Quit with a live session; no agent child process remains. |
| DESK-009 | Main window: label `main`, title `Verre`, 1280×820, minimum 900×600, centered, built hidden, then shown and focused unless it should start hidden. | `T/src/lib.rs:270-282, 334-337, 462-472`; `T/src/placement.rs:10` | First run on an empty `VERRE_HOME`. |
| DESK-010 | Placement memory: position, logical inner size, maximized. Saved 500 ms after move/resize events settle and on close request; not while minimized or full screen. Maximized stores the rectangle it restores to. Stored as `state.json.window`. | `T/src/placement.rs:12-15, 96-193`; `C/home.rs:76-85, 297-306` | Move, resize, maximize, restart. Test `the_window_placement_survives_a_restart`. |
| DESK-011 | Multi-monitor and DPI: restore only if a 100×32 logical grip strip is on some work area; keep the rectangle if it also fits, else center on the holding screen (or primary) and shrink to fit. Positions are physical pixels on Windows and logical elsewhere; sizes are always logical. A native build must be per-monitor DPI aware on Windows or positions change meaning. | `T/src/placement.rs:17-94` | Tests at `T/src/placement.rs:182-260`; unplug the second screen, restart; mix 100% and 150% screens. |
| DESK-012 | Theme at boot and live: native window theme from `prefs.local.theme` (dark, light, else system) and background from `themeBg` (`#rrggbb`), else `#0a0a0a` dark / `#fcfcfc` light, set before first show and updated on change. The page also caches `verre:boot-bg`/`boot-mode` in localStorage for its first paint and writes `themeBg` when the palette changes. | `T/src/lib.rs:265-282, 338-354, 414-441`; `C/service.rs:2663-2679`; `W/state/prefs.ts:453-517`; `apps/web/index.html:49` | Cold start in dark, light and a custom palette; no white flash. Change theme while open. |
| DESK-013 | Windows custom title bar: no system decorations, shadow on, opaque. The page draws 46 px minimize, maximize/restore (glyph follows state) and close (hover `#e81123`) buttons, localized, `tabIndex=-1`. | `T/src/lib.rs:283-288`; `W/components/WindowChrome.tsx:15-57` | Visual check; resize from edges; Win+arrows; Win11 snap hover (HTML buttons; not verified). |
| DESK-014 | Empty parts of top bars drag the window; double-click maximizes. Controls, portals and open dialogs/menus are excluded. Windows uses CSS `app-region`; macOS and old WebView2 use mouse handlers. | `W/components/WindowChrome.tsx:6-8, 59-91`; `W/index.css:53-77`; `W/lib/desktopChrome.ts:102-105` | Drag every header; click a header with a menu open: it closes, no drag. |
| DESK-015 | Headers keep clear of window controls: 152 px end padding (Windows), traffic-light start padding (macOS, none in full screen). The Verre name is hidden in the macOS sidebar row. | `W/components/WindowChrome.tsx:93-121` | Sidebar collapsed/expanded, right drawer open, narrow width. |
| DESK-016 | macOS overlay title bar with hidden title. Traffic lights are centered in a 48 pt strip, measured from a never-shown `NSWindow`; x=16. CSS divides strip height and 90 px inset by the zoom. | `T/src/lib.rs:40-43, 289-298, 546-585`; `W/index.css:46-51` | macOS at zoom 0.8/1.0/1.5 and two OS versions. |
| DESK-017 | Maximized (Windows) or full screen (macOS) is pushed to the page on resize/move; the page re-queries after reload. | `T/src/lib.rs:655-678`; `W/lib/desktopChrome.ts:56-100, 257-274` | Maximize by Win+Up; button glyph changes. |
| DESK-018 | Linux keeps the system title bar. | `T/src/lib.rs:299-300` | Visual check. |
| DESK-019 | The page receives `{platform, chrome, embeddedCore}`. "Background" settings (start at sign-in, close to tray) show only with an embedded core and a local client. | `T/src/lib.rs:301-305`; `W/lib/desktopChrome.ts:29-54`; `W/components/settings/SettingsView.tsx:1972-1980` | Compare Settings → General in desktop, browser and paired phone. |
| DESK-020 | Close to tray (`closeToTray`, default off, read at close time): hide the main window and report it hidden; paired-host windows stay. When off, closing the main window also closes host windows and the app exits. | `T/src/lib.rs:597-612`; `C/home.rs:320-322`; `W/components/settings/SettingsView.tsx:1115` | Toggle and close. AppImage smoke asserts exit code 0 with it off. |
| DESK-021 | Tray icon: left click (button up) restores the window; the menu opens on right click only. macOS uses the monochrome 36×36 template `menu.png`; others use the app icon. On Linux the AppIndicator backend emits no click events, so only the menu works (`tray-icon` `lib.rs:605-607`). | `T/src/lib.rs:939-981`; `T/icons/menu.png` | Test `macos_menu_bar_template_icon_decodes_as_monochrome`; click on each OS. |
| DESK-022 | Tray menu: en "Open Verre"/"Quit"; zh "打开 Verre"/"退出"; zh-Hant "開啟 Verre"/"結束"; ja "Verre を開く"/"終了"; ko "Verre 열기"/"종료"; es "Abrir Verre"/"Salir"; de "Verre öffnen"/"Beenden"; fr "Ouvrir Verre"/"Quitter". Follows the UI language live; `system` or unsupported falls back to the OS (Windows preferred UI languages then locale name; else `LC_ALL`, `LC_MESSAGES`, `LANG`), then English. `zh-TW/HK/MO/Hant` map to zh-Hant. | `T/src/lib.rs:164-178, 680-821`; `C/service.rs:2655-2661` | Test `tray_labels_and_badge_icon_match_language_and_counts`; switch language with the tray present. |
| DESK-023 | Tray Quit calls `exit(0)` at once. There is **no** confirmation when background work is running, although AGENTS.md rule 4 asks for one. Decide this for the native build. | `T/src/lib.rs:952-956` | Start a long background command, choose Quit: no prompt. |
| DESK-024 | Restoring the window: unminimize, show, focus, re-apply a non-zero badge (Windows drops the overlay on hide), report visible. | `T/src/lib.rs:983-996` | Badge present, hide to tray, reopen. |
| DESK-025 | macOS: clicking the Dock icon with no visible window restores it. | `T/src/lib.rs:181-185` | macOS with close to tray on. |
| DESK-026 | Visibility drives presence: the shell tells the page when hidden (WebView2 may still say visible); the page sends `app.presence {visible}`. The core uses it for protocol history polling, auto-update timing and push. A native UI must report hide, show and minimize itself. | `T/src/lib.rs:998-1004`; `W/state/store.ts:1178-1185, 1253-1257`; `C/presence.rs:16-60` | Hide to tray and watch that protocol agents are not polled. |
| DESK-027 | `--autostart`: window starts hidden; a second instance with this arg does not focus. The page postpones reopening the last thread until visible, so login does not wake an agent. | `T/src/autostart.rs:4-12`; `T/src/lib.rs:97-101, 270-274`; `W/state/store.ts:352-390` | Run with `--autostart`; open from tray; agent starts only then. |
| DESK-028 | Start at sign-in, current user, entry `Verre`, state read from the OS each time: Windows `HKCU\…\Run\Verre` = `"<exe>" --autostart` (disable also removes `StartupApproved\Run\Verre`); macOS `~/Library/LaunchAgents/Verre.plist` (Label `Verre`, bundle id association, exe + `--autostart`, RunAtLoad); Linux `~/.config/autostart/Verre.desktop`, using `$APPIMAGE` if set. | `T/src/autostart.rs:1-66`; `T/src/lib.rs:72-90`; `W/components/settings/SettingsView.tsx:1158-1184` | Toggle and inspect the entry; disable in Task Manager and reopen Settings. |
| DESK-029 | After an update restart the window returns hidden or shown as before (marker older than 10 min ignored), overriding `--autostart`; remote access that was on comes back. | `T/src/lib.rs:270-274`; `C/updater.rs:366-372, 457-498`; `C/server/auth.rs:339-366` | Core test `a_restart_marker_is_used_once_and_expires`; websocket test (update brings remote access back). |
| DESK-030 | Badge count and tone are computed by the page: top-level threads awaiting input (tone "input"), plus unread completed non-archived ones when scope is `attention`, plus other paired hosts; honours `badgeEnabled` and clear-on-focus. Sent as `app.setBadge` only by the local desktop window. | `W/lib/notifications.ts:195-226`; `W/state/store.ts:1060-1084`; `C/server/rpc.rs:657-662`; `C/service.rs:180-188` | Web unit tests `notifications.test.ts`; finish a turn while elsewhere. |
| DESK-031 | Windows taskbar overlay: 32×32 canvas, 25 px squircle top-right, `1`–`9` or `9+`, blue (attention) or amber (input), none at 0. | `T/src/badge.rs:1-143`; `T/src/lib.rs:825-831, 846-851` | Tests `T/src/badge.rs:390-429`; visual on light and dark taskbar. |
| DESK-032 | macOS Dock tile: app icon with a 128 px badge at 31% of the tile, top-right; falls back to the system badge count; cleared at 0. | `T/src/lib.rs:832-840, 853-937` | macOS visual. |
| DESK-033 | Linux: `set_badge_count`; visibility depends on the desktop environment. | `T/src/lib.rs:841-844` | GNOME/KDE visual. |
| DESK-034 | System notifications. The page decides (finished / needs input / failed switches, background only, popup vs sound, not on remote devices) and calls `app.notify` with title = thread title, body = localized text (+ host name). The core drops it unless notifications are enabled with a popup mode. The shell attaches `threadId`/`hostId`. Windows uses AUMID `io.github.eveningstudy.verre` (not from `target/`); macOS registers the bundle id. | `W/state/store.ts:524-542`; `C/server/rpc.rs:652-656`; `C/service.rs:190-200`; `T/src/lib.rs:386-409`; vendored `desktop.rs:487-528` | Background a finishing turn in each mode. |
| DESK-035 | Clicking a notification restores the window and emits `app.navigate`; the page switches host if needed and opens the thread. On Windows a click registers only while the toast is on screen, not from Action Center (plugin note). | `T/src/lib.rs:370-385`; `C/service.rs:176-178`; `W/state/store.ts:740-743`; vendored `desktop.rs:108-112, 715-730` | Click toasts for a local and a paired-host thread; websocket test checks navigate is local only. |
| DESK-036 | Notification chimes (glass, classic, marimba) are synthesized by the page with Web Audio, unlocked on first input. A native UI must produce them. | `W/lib/notifications.ts:72-193`; `W/state/store.ts:535, 1095-1097` | `notificationAudio.test.ts`; listen in sound-only mode. |
| DESK-037 | Clipboard image paste, Linux fallback: when a paste has no image file and no text, read `image/png` (or a pixbuf) through GTK. Other platforms return empty because the WebView delivers images. A native UI needs clipboard images on all three. | `T/src/clipboard.rs:1-44`; `W/lib/desktopChrome.ts:200-207`; `W/components/chat/Composer.tsx:855-870` | `.github/scripts/smoke-clipboard.mjs`; paste a screenshot on each OS. |
| DESK-038 | OS file drag and drop delivers absolute paths, with a drag-over highlight; not on read-only composers. | `W/lib/desktopChrome.ts:209-255`; `W/components/chat/Composer.tsx:510-547` | Drop an image, a text file, a folder; Edge smoke mocks it (`smoke.mjs:759-797`). |
| DESK-039 | Attach button opens a multi-file system dialog that returns paths. | `W/lib/desktopChrome.ts:187-198`; `W/components/chat/Composer.tsx:525-531` | Manual. |
| DESK-040 | Folder picker with a default path (projects, folder browser, storage folders). | `W/lib/desktopChrome.ts:167-185`; `W/components/FolderBrowser.tsx:130`; `W/components/settings/SettingsView.tsx:2675-2679` | Manual. |
| DESK-041 | Save dialog for downloads (images, preview files, exported threads): max 32 MiB, checked file name, extensions md, pdf, jpg/jpeg, png, gif, webp, avif, bmp, svg, ico; parented; "Saved" toast only if a file was chosen. | `T/src/files.rs:10-82`; `W/lib/download.ts:20-38` | Export a thread; cancel; save an image. |
| DESK-042 | Links leaving the core origin open in the system browser and navigation is cancelled; new windows are always denied; `javascript:`, `data:`, `vbscript:`, `file:` are never opened. | `T/src/lib.rs:113-117, 306-324, 1006-1011` | Click http, mailto, file links in a message. |
| DESK-043 | "Open in own window" for a paired host: HTTPS origin only (no path, query, fragment or credentials), one window per origin (refocused), title `Verre · <origin>`, 1100×780 (min 480×520), http/https external links only, no desktop commands. It loads the host's web UI, so a native build must choose between the system browser and a native remote client. | `T/src/files.rs:28-33, 103-172`; `W/components/HostSwitcher.tsx:145`; `W/lib/desktopChrome.ts:159-165` | Open two hosts; reopen one; close main window. |
| DESK-044 | UI zoom 0.8–1.5 (webview zoom), Ctrl/⌘ `+`, `-`, `0`, desktop only. | `W/lib/desktopChrome.ts:107-119`; `W/state/prefs.ts:321-327, 640-645`; `W/components/Shell.tsx:253-270` | Zoom, restart, value kept. |
| DESK-045 | Desktop keys: new thread is Ctrl/⌘+N (browser: +Shift+O). Mouse back/forward buttons navigate. | `W/lib/keyboard.ts:49-55`; `W/components/Shell.tsx:283-295` | Manual. |
| DESK-046 | Installed font families for the font pickers: DirectWrite (user-locale and en-US names), CoreText, or `fc-list` (5 s, 1 MiB, own process group, AppImage env removed). Hidden (`.`, `@`) names dropped; sorted, unique. | `T/src/fonts.rs:1-183`; `T/src/lib.rs:64-70`; `W/components/settings/FontPicker.tsx:51` | Test `enumerates_non_empty_sorted_font_families`. |
| DESK-047 | Microphone: WebView2 is auto-allowed only for the loopback origin; macOS needs `NSMicrophoneUsageDescription` and the `com.apple.security.device.audio-input` entitlement. | `T/src/lib.rs:332-333, 614-653`; `T/Info.plist`; `T/Entitlements.plist`; `T/tauri.macos.conf.json`; `release.yml:263-286` | Voice input on a fresh profile; release checks the plist and entitlement. |
| DESK-048 | Error window when the core fails to start: heading "Verre could not start" in 8 languages (saved `prefs.local.language` read from `state.json`, else OS) plus the error text. The tray still exists; closing the window quits. | `T/src/lib.rs:157-163, 443-460, 720-739`; `apps/desktop/frontend/error.html:1-88` | Corrupt `config.json`, or lock the data folder with `verre serve`. |
| DESK-049 | `frontend/index.html` ("Starting Verre…") is bundled as `frontendDist`, but no code path loads it: the main window is created only after the core starts. Startup therefore shows no window until then. | `apps/desktop/frontend/index.html:1-24`; `T/tauri.conf.json` (`build.frontendDist`) | Time a cold start. |
| DESK-050 | WebView storage: `~/.verre/webview` on Windows/Linux, incognito on macOS. Windows caps the disk cache at 16 MiB and disables SmartScreen/OOUI features. Settings → Storage counts both profile folders as "Browser". | `T/src/lib.rs:462-493, 537-544`; `C/locations.rs:188` | Storage page. |
| DESK-051 | Draft and last-thread recovery: `~/.verre/desktop-recovery.json` `{threadId, drafts, hosts:{id:{threadId, drafts}}}`, atomic writes, limit 2,000,000 bytes × (1 + saved hosts), 350 ms debounce, flushed on blur/pagehide/unload; first run migrates localStorage. Corrupt file is logged and ignored. | `T/src/files.rs:84-101`; `C/home.rs:265-295`; `W/state/store.ts:262-350`; `W/state/draftStorage.ts:50-93` | Test `desktop_recovery_handles_roundtrip_and_corrupt_file`; type, kill the app, restart. |
| DESK-052 | Security boundary: shell commands work only from the `main` window at the loopback origin; capabilities cover `http://127.0.0.1:*` and `localhost`. | `T/src/lib.rs:54-62, 255-258`; `T/capabilities/default.json`; `T/permissions/*.toml` | Not needed natively; keep remote hosts without local powers. |
| DESK-053 | The shell plugs its updater into the core, so Settings → About checks, installs and shows progress through `app.checkUpdate` / `app.installUpdate` / `update.progress`. | `T/src/lib.rs:120-128, 145-151`; `T/src/updater.rs:27-145` | Settings → About against a newer release. |
| DESK-054 | In an AppImage, `APPDIR`/`APPIMAGE` paths are removed from the environment of agents, openers and `fc-list`. | `crates/verre-agent-api/src/process/appimage.rs:48`; `T/src/fonts.rs` | AppImage smoke asserts it. |
| DESK-055 | NSIS installer: per user, default `%LOCALAPPDATA%\Verre` or the previous folder; 8 languages; Add/Remove entry; Start menu shortcut (desktop one too when passive/silent) with AUMID = identifier; closes a running `verre-desktop.exe` through Restart Manager; installs WebView2 if missing. | `T/tauri.windows.conf.json`; Tauri 2.12.6 `installer.nsi`, `utils.nsh` | `release.yml:316-354` (silent install/uninstall only). |
| DESK-056 | Uninstaller with "Delete the application data" (never during updates): clears `VERRE_HOME` (process and `HKCU\Environment`) and `%USERPROFILE%\.verre`, only if `core.lock` exists and every entry is one Verre creates; otherwise keeps the folder and says so. Subfolders go via `cmd rmdir` so junctions are not followed; a non-empty `scratch` is kept and reported; messages in 8 languages. Chosen storage folders are untouched. | `T/windows/hooks.nsh:1-219` | Test `windows_uninstaller_recognises_everything_in_the_data_directory` (`C/home.rs:1065`; it reads this exact path); manual uninstall with a junction and a stray file. |
| DESK-057 | Uninstall removes the `Run\Verre` value and shortcuts; update mode keeps both. | Tauri `installer.nsi` (Section Uninstall); `T/src/autostart.rs:7-8` | Enable autostart, update, check; uninstall, check. |
| DESK-058 | Icons: `icon.svg` (macOS, 80 px padding) → `icon.icns`; `icon-square.svg` (full bleed) → `icon.ico` and PNGs. `build.rs` reruns on icon/config changes. | `apps/desktop/icon.svg`, `icon-square.svg`; `T/tauri.conf.json:26-35`; `T/build.rs`; `docs/desktop.md` (Icons) | Visual in taskbar, Dock, installer. |

API note: `Core::set_badge`, `notify`, `prefs_set`, `check_update` and `install_update` are `pub(crate)` (`C/service.rs:180, 190, 352`; `C/updater.rs:401, 407`). A native UI either talks to the in-process core over the WebSocket protocol, as the page does, or these need a public API.

## 2. Update and migration

### 2.1 How the current updater works

**Find**

- Endpoint: `https://github.com/EveningStudy/verre/releases/latest/download/latest.json` (`T/src/updater.rs:21-22`, `T/tauri.conf.json` `plugins.updater`).
- Public key: compile-time `VERRE_UPDATER_PUBKEY` (`T/src/lib.rs:120-128`).
- `can_install` needs a non-empty key, and on Linux also `$APPIMAGE` (`T/src/updater.rs:68-73`). `.deb` installs and unsigned builds only check the GitHub API and open the release page.
- If the manifest cannot be read, it falls back to the GitHub `releases/latest` API (`T/src/updater.rs:81-83`; `C/updater.rs:156-215`).
- Newer means `manifest.version > current` (semver). Downgrades are not offered (`allow_downgrades` is unset).
- Release notes: manifest `notes` if present, else the GitHub release body's "What's changed" section (`C/updater.rs:221-357`).
- Platform key lookup: `{os}-{arch}-{installer}` first (`windows-x86_64-nsis`, `darwin-*-app`, `linux-x86_64-appimage`), then `{os}-{arch}` (vendored `updater.rs:753-773`). Only the short keys are published.

**Install trigger**

- Manual: refused while work is active unless forced, and checked again after download (`C/updater.rs:407-455`).
- Automatic (off by default): every 6 h, only after 10 min unused hidden or 30 min visible; each version once (`updateTried`), retry after 1 h on a failed check (`C/updater.rs:359-364, 501-587`).

**Download and verify** (vendored `updater.rs:819-909, 1893-1967`): HTTP GET with `Accept: application/octet-stream`; minisign verification of the whole file; if the signature's trusted comment has `version:`, it must equal the manifest version. `require_signed_version` is off.

**Apply** (`T/src/updater.rs:148-195`): write the restart marker, `prepare_for_update` (5 s), then per platform:

| Platform | What the old app does with the bytes (vendored `updater.rs`) | Restart |
|---|---|---|
| Windows | Must be a PE (treated as NSIS) or MSI. Saved as `%TEMP%\Verre-<ver>-updater-*\Verre-<ver>-installer.exe`, started with `ShellExecuteW`, args `/P /UPDATE /R /ARGS <old argv[1..]>`; then `cleanup_before_exit` and `exit(0)` (lines 1009-1113; `config.rs:40-58`). `installMode: passive`. | Installer relaunches `$INSTDIR\<new main binary>` with those args. |
| macOS | gzip tar; the first path component is stripped and the rest replaces the running `.app` (atomic swap, else rename with backup; admin prompt if not writable) (lines 1486-1630). | `/bin/sh` waits up to 30 s for the old PID, then `open -n -g <bundle> --args …`; fallback `app.restart()` (`T/src/updater.rs:130-138, 197-222`). |
| Linux AppImage | Must be ELF (or tar.gz with an `.AppImage`, only with the `zip` feature). `$APPIMAGE` is backed up and overwritten, permissions kept (lines 1221-1317). | `app.restart()` on the same path. |
| Linux CLI (`verre serve`) | `linux-<arch>-cli` entry: max 256 MiB, minisign check, staged beside the binary, must print the announced version for `--version`, old kept as `<name>.old`, then `exec` (`C/self_update.rs:31-48, 166-247, 301-331`). | `exec` |

### 2.2 Release assets, `latest.json`, signatures

`release.yml:356-412` produces:

| Asset | Used by updater |
|---|---|
| `Verre-<v>-windows-x64-setup.exe` (+`.sig`) | `windows-x86_64` |
| `verre-updater-macos-{arm64,x64}.app.tar.gz` (+`.sig`) | `darwin-aarch64`, `darwin-x86_64` |
| `Verre-<v>-linux-x64.AppImage` (+`.sig`) | `linux-x86_64` |
| `verre-cli-linux-{x64,arm64}` (+`.sig`) | `linux-x86_64-cli`, `linux-aarch64-cli` |
| `Verre-<v>-macos-{arm64,x64}.dmg`, `verre-portable-macos-{arm64,x64}.zip`, `Verre-<v>-linux-x64.deb`, `verre-cli-windows-x64.exe`, `verre-cli-macos-{arm64,x64}` | no |

The draft job requires 20 assets with 6 signatures when signing is configured, otherwise 12 and none; then it folds the `.sig` files into `latest.json` and deletes them (`release.yml:524-613`).

```json
{ "version": "0.8.9", "pub_date": "<RFC 3339>",
  "platforms": { "windows-x86_64": {
      "signature": "<base64 of the whole minisign .sig file>",
      "url": "https://github.com/EveningStudy/verre/releases/download/v0.8.9/Verre-0.8.9-windows-x64-setup.exe" } } }
```

Live 0.8.9 manifest (fetched for this inventory): exactly the six keys above, no `notes`; all signatures are prehashed (`ED`); the four desktop ones carry `version:0.8.9` in the trusted comment, the two CLI ones do not. The public key is the base64 of the minisign public key file. Secrets: `TAURI_SIGNING_PRIVATE_KEY`, its password, `VERRE_UPDATER_PUBKEY`.

### 2.3 Identifiers and on-disk locations

- Product `Verre`, identifier `io.github.eveningstudy.verre`, publisher `github` (Tauri takes the identifier's second part), main binary `verre-desktop`.
- Windows (confirmed on one install): `HKCU\Software\github\Verre` default value = install folder, plus `Installer Language`; `HKCU\…\Uninstall\Verre` with `DisplayVersion`, `InstallLocation`, `MainBinaryName=verre-desktop.exe`; `%APPDATA%\…\Programs\Verre.lnk`; notification settings under AUMID `io.github.eveningstudy.verre`. The user had chosen `D:\Software\Verre`, so the folder cannot be assumed.
- The installed `verre-desktop.exe` 0.8.9 is **not** Authenticode signed. Signing is optional in `release.yml:192-222, 306-314`.
- macOS: bundle wherever the user put it; minimum system version defaults to 10.13. Linux: the AppImage path; `.deb` for package installs.
- Data: `~/.verre` or `VERRE_HOME`.

### 2.4 macOS signing and permissions

Priority (`release.yml:119-191`, `docs/desktop.md`): Developer ID (optional notarization), else a fixed self-signed certificate, else ad hoc (`signingIdentity: "-"`). TCC grants (Documents, microphone) follow the signature, so the native app must use the same certificate and identifier or users are asked again. The repository does not say which of the three published releases use.

### 2.5 What a native build must produce

1. The same six `latest.json` keys, each with `url` and `signature`, signed with the existing minisign key; `version` greater than 0.8.9; any `version:` in the signature equal to it. `tauri signer sign` can still sign (the CLI assets use it).
2. **Windows:** an NSIS installer that accepts `/P /UPDATE /R /ARGS …` (and `/S /NS /D=` for CI), reuses the folder in `HKCU\Software\github\Verre`, keeps the same uninstall key, publisher and AUMID, closes the running app, does not delete the `Run` value or data in update mode, deletes or replaces the old main binary and repoints shortcuts, then relaunches with the forwarded args. The WebView2 step can go. Do not ship MSI (it would install alongside) or a bare `.exe`. Reusing Tauri's bundler or copying its template are options; neither was tried.
3. **macOS:** `.app.tar.gz` with one top directory containing `Contents/`, same `CFBundleIdentifier`, executable still named `verre-desktop`, microphone usage string and entitlement, same signing identity. Keep DMG for new installs.
4. **Linux:** one self-contained ELF, normally an AppImage, in the `linux-x86_64` slot, honouring `$APPIMAGE`; keep the `.deb` manual. Keep the AppImage environment cleanup.
5. The app must accept the old argv (`--autostart`, `--new-instance`), consume `state.restart` (hidden window, remote access), and keep DESK-002's IPC names and DESK-028's autostart entry (or rewrite the entry on first run).
6. Its own updater for later releases must keep endpoint, key and formats. `C/self_update.rs` already has download, minisign verification and version probing for Linux; Windows and macOS apply logic currently lives only in the Tauri plugin and would have to be written.
7. Update `release.yml` (version check reads `tauri.conf.json`, lines 53-80; `verre-desktop` paths at 271 and 325), the workspace member list, and the `hooks.nsh` path compiled into the `home.rs` test.

### 2.6 What the old version must still read after a downgrade

A downgrade is a manual installer run (the NSIS default allows it). The old code then opens the same folder.

| File | Requirement |
|---|---|
| `config.json` | `Settings` is `serde(default)` and ignores unknown fields, but **drops them on its next write** (`crates/verre-proto/src/rpc.rs:1419-1481`). New enum values (notification mode, sound, badge scope/clear) fail startup. |
| `state.json` | Same rules (`C/home.rs:36-74`). Keep `localToken`, `localSessionHashes`, `devices`, `threads`, `projects`, `options`, `prefs`, `remote`, `lanAddress`, `pushKey`, `locations`, `hosts`, `port`, `restart`, `updateTried`, `window`, with the same types; `window` units as in DESK-011. New top-level data is lost on the old version's first write. |
| `prefs.local` (inside `state.json`) | The desktop's UI preferences (`C/server/auth.rs:165-170`). A native UI must read and write the same keys: `theme`, `language`, `themeBg`, `uiZoom`, `sidebar*`, fonts, `keybindings`, `unreadCompleted`, `filters`, etc. (`W/state/prefs.ts:107-200`). |
| `desktop-recovery.json` | Shape in DESK-051; draft = `{text, mentioned, attachments?:[{ref,mimeType,size}], images?, pending?}`. |
| `attachments/<sha256(device)>/<id>` | Draft image references; device `local`. |
| `index.db` | `user_version` is 6 (`C/storage.rs:784-890`). Old code skips newer migrations; only corrupt files are rebuilt (`C/storage.rs:157-188`). Additive changes only; other open errors leave an in-memory index with a warning. |
| `raw/`, `side/`, `scratch/`, `voice/`, `logs/` | Keep names and formats. |
| Any new top-level entry | Add it to `hooks.nsh`, otherwise the old uninstaller refuses to delete the folder. |

The `webview/` profile holds only caches for the desktop (preferences are in `state.json`, drafts in `desktop-recovery.json`); a native build can leave it, and it must stay in the uninstaller list.

### 2.7 Open questions

- Which macOS signature do published releases carry?
- Is there a test machine for a real 0.8.9 → native upgrade on each platform? Nothing in CI covers an upgrade.

## 3. Core-side performance optimizations that already exist

These live below the UI and survive the rewrite, provided the native UI uses the same paging, collapsing and events.

| ID | Optimization | Source |
|---|---|---|
| CORE-P01 | Separate read-only SQLite connection for lists, search and lookups beside the WAL writer; live summaries in an `attached` table visible to both. | `C/storage.rs:15-20, 189-199, 233-235` |
| CORE-P02 | `journal_mode=WAL`, `synchronous=NORMAL`, `temp_store=MEMORY`. | `C/storage.rs:15-18, 196-198` |
| CORE-P03 | Indexes for agent, recency, hint, source, untyped id, links and calls; prepared statements cached. | `C/storage.rs:21-49, 265-369` |
| CORE-P04 | Hourly `VACUUM` only when ≥64 MiB and ≥25% of pages are free, then WAL truncate. | `C/storage.rs:202-231`; `C/service.rs:2304-2321` |
| CORE-P05 | Re-projecting an unchanged transcript skips relinking; links are recomputed only for affected threads. | `C/storage.rs:516-560, 1039` |
| CORE-P06 | Separate listing mark and indexed-content mark: unchanged transcripts are not re-read, interrupted indexing resumes, failed files retry only after they change. | `C/history.rs:35-44, 76, 560-575, 700-750, 806-812` |
| CORE-P07 | Listed sessions are published in batches of 32 during long syncs; transcripts are queued newest first and read one at a time per agent. | `C/history.rs:757, 800-803, 869-895` |
| CORE-P08 | File watching with 350 ms debounce and drain; relevance filter (ignores `-shm`); watches only for enabled agents and renewed when a folder is replaced. | `C/history.rs:254-272, 329-408, 1368-1392` |
| CORE-P09 | Fallback scan every 60 s (5 s only if a watch failed); change scans wait until a client is visible; queue drains at 250 ms, idle loop 3 s. | `C/history.rs:46-48, 109-135, 397-401` |
| CORE-P10 | Protocol-only agents are asked only when a client is on screen, with 60 s / 2 min / 10 min gaps and 1→30 min backoff. | `C/history.rs:46-54, 137-180` |
| CORE-P11 | Live sessions are indexed every 500 ms only when dirty; missed ticks skipped. | `C/history.rs:1171-1195`; `C/sessions.rs:873-878` |
| CORE-P12 | Blocking file and DB work runs on `spawn_blocking`. | `C/history.rs:1281`; `C/service.rs:2306` |
| CORE-P13 | Codex inventory reused while a digest of rollouts and database/WAL stamps is unchanged. | `C/history/native/codex.rs:21-90` |
| CORE-P14 | Antigravity `ListCache`: summaries, per-conversation facts and CLI logs re-read only when stamps change; keyset batches of 64 keep read transactions short. | `crates/verre-store-antigravity/src/lib.rs:121-145, 275-289, 356-389, 506-641` |
| CORE-P15 | Claude transcript listing scans with `memmem`/`memchr` and parses only relevant rows (timestamps, types, rewind and queued markers). | `crates/verre-agent-claude/src/history.rs:192-200, 599-610, 697-707, 815-845` |
| CORE-P16 | Foreign SQLite opened read-only without creating files: `immutable=1` without WAL, else `readonly_shm=1`, 10 ms busy timeout. | `crates/verre-store-sqlite/src/lib.rs:132-174` |
| CORE-P17 | Timeline pages: newest first, 512 KiB soft byte budget (always ≥1 item), limit clamps. | `C/sessions.rs:28-30, 1061-1090, 2673-2690` |
| CORE-P18 | Finished tool calls over 1 KiB are collapsed in pages; bodies are fetched when opened. | `C/collapsed.rs:8-20`; `C/sessions.rs:1030-1045, 3672-3695` |
| CORE-P19 | Running tool output is throttled: 200 ms plus 1 ms per KiB (about 1 MiB/s); held updates flush later. | `C/sessions.rs:31-35, 3420-3485, 3697-3700` |
| CORE-P20 | At most 64 dormant timelines stay in memory (least recently used evicted). | `C/sessions.rs:23, 175-192` |
| CORE-P21 | Idle release of sessions and agent processes; unused warm processes go after 60 s; guarded by running turns and background descendants. | `C/registry.rs:21, 267-296`; `C/sessions.rs:2380-2495` |
| CORE-P22 | One shared process per agent (Codex app-server, ACP `Shared` scope) except per-workspace presets. | `C/registry.rs:333-450` |
| CORE-P23 | Agent detection cached until refresh, run in parallel; missing binaries rechecked at most each minute and only while visible. | `C/service.rs:389-440, 540-545, 630-665` |
| CORE-P24 | Slow quota commands read separately so they do not delay startup. | `C/service.rs:758-766` |
| CORE-P25 | Options served from cache and revalidated in the background at most every 10 min (passive agents); idle reads back off 60 s→30 min; cache bounded per agent. | `C/service.rs:1304-1345, 2461-2500`; `C/sessions.rs:36-45, 286-420` |
| CORE-P26 | Rate-limit feed: 250 ms debounce plus 60 s poll, 512 KiB cap. | `C/rate_limits.rs:22-32, 236-245` |
| CORE-P27 | WebSocket gzip (fast) for remote clients at ≥4 KiB, off the runtime at ≥64 KiB, only if smaller; loopback stays plain. | `C/server.rs:51-52, 413-435` |
| CORE-P28 | Backpressure: 32 concurrent requests, priority methods, one coalesced `app.resync` instead of an unbounded backlog, send timeout 15–90 s by size. | `C/server.rs:369-411, 524, 682-750` |
| CORE-P29 | `assets/*` served immutable for a year, HTML `no-cache`; UI embedded in the binary. | `C/server.rs:1057-1061` |
| CORE-P30 | PDFs streamed in 64 KiB chunks, 4 at once; 4 concurrent uploads. | `C/server.rs:60-63, 945-960` |
| CORE-P31 | Images go by reference (`attachments/`) instead of inside WebSocket messages. | `C/attachments.rs:22-26, 133-170` |
| CORE-P32 | Bounded storage: wire log ring 4 MiB per session, raw folder 7 days / 32 MiB, logs 2×256 KiB, attachments 256 MiB / 14 days. | `crates/verre-agent-api/src/wirelog.rs:46-50, 178`; `C/home.rs:22-23, 624-649, 700-719`; `C/attachments.rs:171-207` |
| CORE-P33 | Bounded reads: preview text 256 KiB, image 4 MiB, PDF 16 MiB; file search visits ≤100k entries; DeepSeek line/log caps. | `C/workspace.rs:27-29`; `C/files.rs:270`; `C/history/native/deepseek.rs:17-18` |
| CORE-P34 | Voice models load on demand, evicted after 120 s idle, unloaded before an update. | `C/voice.rs` (`evict_idle`, `unload`); `C/service.rs:540, 561` |
| CORE-P35 | Release notes cached per version with a 5 s limit; update checks every 6 h. | `C/updater.rs:226-250, 359-364` |
| CORE-P36 | Release profile: `opt-level="s"`, thin LTO, 4 codegen units, stripped, `panic=abort`. | `Cargo.toml` `[profile.release]` |

## 4. Tests and CI

### 4.1 Rust tests

Integration tests:

| Test | Harness | Covers | Shell / update / packaging relevance |
|---|---|---|---|
| `crates/verre-core/tests/websocket.rs` (+`fixtures/`) | custom (`harness=false`) | HTTP/WS auth, remote proxy, LAN, pairing, attachments, remote recovery, fake Claude/Codex, and a footprint check (nothing changes outside `.verre`) | Remote clients cannot call `app.notify`, `app.installUpdate`, `autoUpdate`; `app.navigate` reaches only local; remote access returns after an update restart. Its `--browser-fixture` mode drives the Edge smoke. |
| `crates/verre-cli/tests/serve.rs` | tokio | `verre serve` loopback, health, local auth | server only |
| `crates/verre-agent-api/tests/transport.rs` | custom | process transport and reaping | child lifetime |
| `crates/verre-agent-claude/tests/fake.rs`, `verre-agent-codex/tests/fake_app_server.rs`, `verre-agent-acp/tests/fake_acp.rs` | custom | adapters, no injection | none |
| `verre-agent-{claude,acp}/tests/live.rs`, `verre-store-antigravity/tests/live.rs`, `verre-agent-codex/src/live.rs` | `#[ignore]` | real agents | none |

Unit tests tied to this area: `T/src/lib.rs` (profile cleanup, instance tags, tray labels and badge, template icon), `placement.rs` (3), `badge.rs` (2), `fonts.rs` (1); `C/updater.rs` (7), `C/self_update.rs` (6, Linux only), `C/home.rs` (8, incl. uninstaller list, placement, recovery), `C/locations.rs` (9). The desktop `updater.rs`, `files.rs`, `autostart.rs`, `clipboard.rs` and `core.rs` have no tests.

### 4.2 Web tests and scripts

- `tsc --noEmit`, `check:i18n`, `vitest run` (29 files, default Node environment), `vite build`.
- `apps/web/scripts/smoke.mjs`: headless Edge/Chrome against the websocket fixture, including voice with a fake mic and a mocked Tauri bridge (drop, file dialog).
- `apps/web/scripts/shots.mjs`: screenshots, not in CI.
- `scripts/check-acp-registry.mjs` (ACP registry and npm drift) and `scripts/check-native-options.mjs` + `native-surface.json` (Codex/Claude switches). No browser; unaffected.

### 4.3 CI workflows

| Workflow / job | Platforms | Steps |
|---|---|---|
| `ci.yml` `check` (push, PR, release) | windows, macos, ubuntu 24.04 | web typecheck, i18n, test, build; `cargo fmt`, clippy `--all-features -D warnings`, `cargo test --workspace --all-features` (includes the desktop crate, so Linux installs WebKitGTK deps); Windows only: Edge smoke with TLS proxy |
| `ci.yml` `static-cli` | linux x64, arm64 musl | build, health check on Alpine (`smoke-static-cli.sh`) |
| `release.yml` `verify` | as `ci.yml` without static CLI | |
| `release.yml` `build` | windows x64, mac arm64/x64, linux x64 | version check, signing setup, `tauri build`; Linux AppImage smoke; macOS arch, signature, plist, entitlement, staple checks; CLI build and Windows signing; Windows silent install, signature check, uninstall |
| `release.yml` `linux-cli` | linux x64, arm64 | build, Alpine smoke, sign |
| `release.yml` `draft` | ubuntu | asset count, `latest.json`, draft release |
| `native-drift.yml`, `acp-drift.yml` | ubuntu, weekly | drift scripts, open or update an issue |

`smoke-appimage.mjs` checks: a native window titled `Verre` (via `xwininfo`), served HTML/JS equal to `apps/web/dist`, local auth, a Python ACP agent with preserved env and no `APPDIR`/`APPIMAGE`, system MIME open of a path with spaces, `WM_DELETE_WINDOW` → exit 0 and port closed. It then runs `smoke-clipboard.mjs` (real Ctrl+V with an X11 PNG clipboard).

### 4.4 What depends on a browser or WebView

| Check | Dependency | Fate with a native UI |
|---|---|---|
| Edge smoke | Edge/Chrome | Keep for the web/phone UI; its Tauri mocks (drop, dialog) become dead. |
| AppImage smoke | X11 window titled `Verre`; software WebKit env vars; the server serving `dist` | Window, close, ACP, opener and server parts carry over if the title and embedded server stay. |
| Clipboard smoke | WebKitGTK page calling `__TAURI_INTERNALS__.invoke("clipboard_image")` via `VERRE_DESKTOP_URL` | Rewrite. |
| Web vitest, typecheck, build | Node only | Stay while the web UI ships. |
| Rust tests | none at run time (Linux needs WebKitGTK to compile the desktop crate) | Deps shrink. |
| macOS/Windows release checks | none (app is not launched) | Keep; adapt paths. |
| `VERRE_DESKTOP_URL`, `--browser-fixture` | WebView / browser | The fixture stays for the web UI. |

### 4.5 Gaps a native UI should close

- No test launches the Windows or macOS app.
- No upgrade test (old install → new package), and no test of the desktop `UpdateDriver`.
- No automated coverage of tray, single instance, autostart, notifications, badges on a real desktop, or the NSIS data-removal hooks beyond the name list.
- Desktop behaviour now tested only through web unit tests (badge rules, notification audio, draft storage, update state) needs native equivalents.

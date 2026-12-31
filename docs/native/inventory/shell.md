# Inventory: navigation, shell and drawers

This is the behaviour a native Rust UI must reproduce. It was derived from reading the source; nothing was run or built, so the "How to verify" column describes checks that have not been executed.

Conventions:

- Source paths are relative to `apps/web/src/`. `desktop:` means `apps/desktop/src-tauri/src/`. `public:` means `apps/web/public/`.
- "Mock" means the dev web UI opened with `?mock=1`. Add `&chrome=windows` or `&chrome=macos` to preview window chrome (`lib/desktopChrome.ts:44-49`). Other preview parameters: `?panel=raw|changes`, `?palette=1`, `?sidebar=1`, `?lang=`, `?theme=` (`state/store.ts:447-451`).
- "Quiet" means no dialog, menu or listbox is open and the command palette is closed (`lib/utils.ts:41-43`, `components/Shell.tsx:221`).
- "Attention" is one of input, error or running (`state/threadState.ts`, `threadAttention`).
- "Narrow" is a viewport below 48rem (768px). "Coarse" is a touch pointer.
- Chat internals (composer, timeline, request cards) belong to the chat inventory. They appear here only where they open drawers or own keyboard shortcuts.

## 1. Behaviours

### 1.1 Boot, sign-in and pairing

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-001 | Before render: apply theme and language, take the pairing code (`#pair=` or `?code=`) and the local token (`#token=`) from the URL and strip them. Load the client, desktop recovery and the locale; the locale load is abandoned after 500ms. | `main.tsx:12-23`; `components/PairingPage.tsx:19-32`; `api/session.ts` `takeLocalToken` | Open with `#token=x`; the address bar loses it. |
| SHELL-002 | Auth states: `checking` (centred spinner), `pair` (pairing page), `error` ("Connection lost. Reconnecting…" plus an underlined Retry), `ok` (shell). Concurrent checks are ignored. Sync starts only in `ok`. | `App.tsx:24-64` | Stop the core, reload, press Retry. |
| SHELL-003 | When a session is lost later (`authLost`), the pairing page replaces the shell and reloads after pairing. A paired device also drops drafts and unsent state. | `App.tsx:55`; `state/store.ts:1117-1130` | Revoke a paired device from Settings. |
| SHELL-004 | `<html lang>` follows the display language. | `App.tsx:20-22` | Change language in Settings. |
| SHELL-005 | On a loopback hostname the pairing page shows only "Reopen Verre" and an explanation (no form). | `components/PairingPage.tsx:42-51` | Open 127.0.0.1 without a token. |
| SHELL-006 | Pairing form: code input (autofocus, trimmed, mono, centred, wide tracking, placeholder `503bb401`), device name (max 100, default from user agent: iPhone, iPad, Android, Mac, Windows PC, Browser), "Remember this browser" checkbox (default on). Submit disabled while busy or code under 4 characters. Enter submits. | `components/PairingPage.tsx:9-17,52-121` | Type 3 then 4 characters. |
| SHELL-007 | Pairing errors inline: 401 → incorrect/expired; 429 → too many attempts; timeout → "Pairing timed out"; other → server message or "Pairing failed". Retries reuse the same proposed session token until code or name changes. | `components/PairingPage.tsx:55-77,95-110` | Enter a wrong code repeatedly. |
| SHELL-008 | Agent sign-in, paired device: shows "sign in on the host" and a "Check" button only. | `components/SignIn.tsx:80-97` | Paired browser with a signed-out agent. |
| SHELL-009 | Agent with no auth methods: terminal hint with copyable command (`claude auth login`, `codex login`, `kiro-cli login`, `devin auth login`; other agents none). Copy icon becomes a check for 1.2s. "Check" refreshes agents. | `components/SignIn.tsx:12-19,99-143` | Mock signed-out agent. |
| SHELL-010 | Agent with auth methods: one button per method (first primary, description as tooltip), all disabled while one is pending (spinner, "Signing in…"). A device flow shows message, large mono code with copy, external URL, "Waiting for {agent}" spinner and "Check". | `components/SignIn.tsx:65-78,145-198` | Start a device-code sign-in. |
| SHELL-011 | While a device flow waits, window focus re-checks sign-in. Concurrent refreshes share one request. When the agent reports signed in, the result clears and `onDone` runs. | `components/SignIn.tsx:32-63` | Finish in browser, return to the window. |

### 1.2 Routing and history

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-012 | Views: empty, thread `<id>`, new (`project`, `agent`), settings `<section>` (unknown section → general). The thread view is remounted per thread id. A refused host overrides every view except settings. | `state/store.ts:233-259`; `components/Shell.tsx:373-385` | Visit `/settings/nope`. |
| SHELL-013 | Back/forward history is app-owned: an index per entry plus a maximum kept in session storage. Back never leaves the app. Navigating to the same URL adds no entry; `replace` rewrites the current one. | `state/store.ts:1661-1695,1705-1737` | Press Back repeatedly from start. |
| SHELL-014 | Every navigation closes the mobile sidebar, closes a `child`, `children` or `side` drawer when the view or thread changes (raw, changes and preview stay), closes find when leaving its thread, and clears the target thread's unread mark. | `state/store.ts:1261-1276` | Open side drawer, switch thread. |
| SHELL-015 | Launch at the root reopens the last open thread (desktop recovery file or browser storage; settings visits do not overwrite it). In a hidden window the reopen waits until visible, so login launch does not wake an agent. Visiting the start or new view clears the remembered thread. A missing thread falls back to the start page silently. | `state/store.ts:369-419` | Quit on a thread, relaunch. |
| SHELL-016 | Start page is shown (replace) when the open thread is removed or deleted. | `state/store.ts:675-710,2281-2290` | Delete the open thread. |
| SHELL-017 | A notification click (`app.navigate`, or the web push worker message) opens the thread, switching host first if needed. | `state/store.ts:740-743,1186-1192` | Click a notification. |
| SHELL-018 | Failed thread load: sign-in card, "reconnecting" spinner, or message with Retry and "Back to list". "Back to list" goes to the start page and opens the sidebar on narrow screens. | `components/chat/ThreadView.tsx:119-165` | Open a bogus `/t/x`. |

### 1.3 Shell layout, responsive behaviour and global handlers

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-019 | Layout: sidebar, main column, optional right drawer (inside the thread view). Always mounted on top: palette, lightbox, window controls, connection banner (hidden when host refused), toasts, release-confirm dialog. Tooltip delay 400ms. | `components/Shell.tsx:331-392`; `App.tsx:66` | Inspect layout. |
| SHELL-020 | Window title becomes `<host> · Verre` when another host is shown. | `components/Shell.tsx:175-177` | Switch host. |
| SHELL-021 | Desktop-width sidebar: default 256px, resizable 200–420 by a 6px handle on its right edge (highlight on hover and drag, col-resize cursor, pointer capture, primary button only). Text selection is off while dragging. Width is persisted on release. Double-click resets to 256. | `components/Shell.tsx:298-328,357-369`; `state/prefs.ts:313-319` | Drag, double-click. |
| SHELL-022 | Dragging below 152px previews a collapsed sidebar; releasing there collapses it (stored width unchanged). Pointer cancel behaves like release. | `components/Shell.tsx:308-328` | Drag far left and release. |
| SHELL-023 | Collapse animates width and border over 200ms ease-out; the content keeps its width and is clipped, not reflowed. A collapsed sidebar is inert (unfocusable). Collapsed state is persisted. | `components/Shell.tsx:341-356`; `state/prefs.ts:703-706` | Toggle and Tab around. |
| SHELL-024 | Narrow: the sidebar is a modal left drawer, width min(20rem, 100vw − 3rem), 40% black backdrop, 250ms slide, top safe-area padding, with the same content. Backdrop, Escape or any navigation closes it. | `components/Shell.tsx:62-74` | Resize below 768px. |
| SHELL-025 | Page headers show a "toggle sidebar" button on narrow screens, an "expand sidebar" button (tooltip with shortcut) on wide screens when collapsed, and a host tag (on wide screens only when collapsed). | `components/Shell.tsx:34-60` | Collapse; resize. |
| SHELL-026 | Connection banner: centred pill near the top. Local: "Connecting to Verre…" before first load, "Connection lost. Reconnecting…" after. Remote host: "Connecting to {host}…" or "{host} is offline. Trying again…", plus a "Back to this computer" link. | `components/Shell.tsx:76-99` | Kill the core. |
| SHELL-027 | Releasing a session with background work asks first: "Background work is still running", Cancel or destructive "Release and end them" (forces detach, then info toast). | `components/Shell.tsx:101-129`; `state/store.ts:2452-2468` | Detach a thread with a background process. |
| SHELL-028 | Mouse buttons 4 and 5 go back and forward, ignored while an overlay, palette or lightbox is open. | `components/Shell.tsx:283-289` | Use side buttons. |
| SHELL-029 | Mobile on-screen keyboard: the shell follows the visual viewport height and offset when it shrinks and the page is not pinch-zoomed. | `components/Shell.tsx:179-200` | Mobile browser only. |
| SHELL-030 | UI zoom (desktop shells only): step 0.1, clamped 0.8–1.5, rounded to 2 decimals, persisted, applied to the whole webview. | `components/Shell.tsx:253-269`; `state/prefs.ts:321-327,640-645`; `lib/desktopChrome.ts:107-118` | Ctrl+= / Ctrl+− / Ctrl+0; Ctrl (⌘) and the wheel in the native app. |
| SHELL-031 | Start page: top strip (hidden on wide screens when the sidebar is expanded and there is a native title bar), Verre mark, "Pick a thread or start a new one", "New thread" button, and "Search" with its shortcut key cap (≥640px). | `components/EmptyState.tsx:12-41` | Open `/`. |
| SHELL-032 | The page tells the core whether it is on screen (`app.presence`) on connect, visibility change and desktop tray hide/show. | `state/store.ts:1180-1185,1253-1258` | Hide to tray; watch RPC log. |
| SHELL-033 | On connect: load lists; show one error toast if the search index cannot open; on reconnect refresh storage and reopen open threads. `app.resync` reloads lists and open threads. | `state/store.ts:756-759,1112-1150` | Restart core while open. |

### 1.4 Sidebar: header, footer and structure

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-034 | Title row: Verre mark and "Verre" (paired device: machine hostname), or the host switcher when hosts exist. macOS overlay chrome omits mark and name. Collapse button with shortcut tooltip (hidden on narrow). Row drags the window. | `components/sidebar/Sidebar.tsx:1395-1418`; `components/WindowChrome.tsx:116-121` | Compare `chrome=macos` and `windows`. |
| SHELL-035 | "Search" row opens the palette (tooltip with shortcut). Beside it a "New thread" icon button (no project), marked current on the project-less new view. | `components/sidebar/Sidebar.tsx:1419-1447` | Click both. |
| SHELL-036 | With scope "Verre only", a removable chip appears below search; its × returns to all sessions. | `components/sidebar/Sidebar.tsx:1448-1459` | Set scope in filter menu. |
| SHELL-037 | Footer: Settings gear (highlighted on settings; opens General), usage overview button, update pill, connection dot (pulsing warning, tooltip) when disconnected. Bottom safe-area padding. | `components/sidebar/Sidebar.tsx:1470-1505` | Disconnect core. |
| SHELL-038 | Update pill (never on a paired device): "Update vX" with arrow, or "Updating…" with spinner; opens Settings → About. | `components/sidebar/Sidebar.tsx:976-1000,1486-1497`; `state/updates.ts:135-139` | Mock an available update. |
| SHELL-039 | Section order: **Active**, **Pinned**, then **Projects** and **Quick chats** (preference "projects first", default, or "quick chats first"), **Archived**, "Load older threads". | `components/sidebar/Sidebar.tsx:1193-1366` | Change sidebar order setting. |
| SHELL-040 | Only root threads are listed (children appear under their parent or in drawers). | `components/sidebar/Sidebar.tsx:1027-1029` | Thread with sub-agents. |
| SHELL-041 | **Active**: root threads needing attention or unread, excluding Codex catalog stubs; archived only if busy or "show archived"; internal only if live or "show internal". Ignores scope, agent, source and hidden filters. Order: input, error, running, unread-only; then newest. Heading shows the count. Rows show project basename or "Quick chats" as context, and also remain in their own section. | `state/store.ts:506-512,912-928`; `components/sidebar/Sidebar.tsx:1082,1215-1219` | Run two threads, let one finish off-screen. |
| SHELL-042 | **Pinned**: pinned, not archived, not already in Active, passing filters and not in a hidden project. Heading with count and context labels. Rows also remain in their project. | `components/sidebar/Sidebar.tsx:1083-1091` | Pin a thread. |
| SHELL-043 | **Archived** shelf (only when "show archived" is off): collapsible "Archived (N)", closed unless it holds the open thread; open state persisted. Shows 10, expands to include the open thread, "Show N more" / "Show less". | `components/sidebar/Sidebar.tsx:1092-1100,1352-1363` | Archive 11+ threads. |
| SHELL-044 | "Load older threads" appears while the server cursor exists; disabled with "Loading…" while fetching. | `components/sidebar/Sidebar.tsx:775-788,1365` | 500+ threads or mock cursor. |
| SHELL-045 | Nothing under Projects after load: "No projects yet. Start a thread to add one." or, with agent/source filter or Verre scope, "No threads match the filters". | `components/sidebar/Sidebar.tsx:1340-1342` | Filter to an unused agent. |

### 1.5 Sidebar: quick chats, projects and grouping

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-046 | Quick-chat folder: no cwd; Codex `Documents/Codex/<date>`; `.codex/worktrees`; Claude Desktop `scratch-workspaces`; `.verre`/`.vetro` `scratch`; home dir; configured quick-chat folders. A folder the user added, pinned or hid stays a project. | `lib/quickChats.ts` | `lib/quickChats.test.ts`. |
| SHELL-047 | **Quick chats**: flat list (pinned first, then newest) with heading count and "new quick chat" button; omitted when empty. Shows 5, extends to include the open thread; "Show N more" / "Show less". | `components/sidebar/Sidebar.tsx:603-631,1101-1104,1224-1234` | 6+ quick chats. |
| SHELL-048 | "Projects" heading hosts the filter menu and "Add project" (only if the client may manage the host). | `components/sidebar/Sidebar.tsx:631-640,642-670` | Paired device without management. |
| SHELL-049 | Add project: folder browser → add → expand it → open a new thread there; failure toasts. | `components/sidebar/Sidebar.tsx:654-668` | Add a folder. |
| SHELL-050 | Git worktrees are folded into the main repo's project when the main repo is a known project, unless the worktree project is pinned or its hidden state differs. Their threads show the branch (or folder) as context. Worktrees are queried for the first 24 visible existing projects. | `components/sidebar/Sidebar.tsx:1015-1024,1042-1064,1281-1284` | Repo with a worktree thread. |
| SHELL-051 | Duplicate project names get the parent folder name as a muted suffix. | `components/sidebar/Sidebar.tsx:1119-1126` | Two folders named `app`. |
| SHELL-052 | **Main list**: sticky projects (pinned; any thread needing attention or unread; holds the open thread) and those with threads (or user-added/pinned) active within the "recent activity" days (0 = no cutoff; recomputed once a minute). Order: pinned first, then latest activity. | `components/sidebar/Sidebar.tsx:1131-1151` | Set activity window to 1 day. |
| SHELL-053 | **Older projects (N)**: collapsed section for projects outside the window; open state persisted. | `components/sidebar/Sidebar.tsx:816-837,1149,1322` | Old project. |
| SHELL-054 | **Missing & temporary folders (N)**: non-sticky projects whose folder is gone or looks temporary (`tmp.`/`scratch-`/`temp-` names, `.orchestra`, `.verre`, `/temp/`, `/tmp`, `/var/folders`), only if they have threads, plus the "Other folders" pseudo-project (threads whose cwd is no known project). Collapsed by default. | `components/sidebar/Sidebar.tsx:1114-1118,1145-1148,1323-1339`; `lib/quickChats.ts` `isScratchOrTempPath` | Delete a project folder. |
| SHELL-055 | A project with no visible threads is listed only if user-added, pinned, sticky or with more on the server. With an agent/source filter, only projects with matches or the open thread. With "Verre only", unpinned projects without Verre threads disappear, including empty added folders. | `components/sidebar/Sidebar.tsx:1243-1244` | Filter by agent. |
| SHELL-056 | Default expansion: pinned, holding the open thread, or with a running/awaiting thread; if none qualifies, the first project. An explicit user toggle (persisted per path) overrides. Older/missing entries default closed. | `components/sidebar/Sidebar.tsx:1196,1246-1249,1308-1321`; `state/store.ts:2554` | Toggle, restart. |
| SHELL-057 | Per project: pinned first then newest; 5 shown, extended to include the open thread or its parent. Footer row is "Show N more" (local hidden + server remainder), then "Load N more" (server page of 200), then "Show less". There is no server remainder under an agent/source filter, "Verre only", or for "Other folders"; a project with nothing loaded but more on the server shows only "Load N more". | `components/sidebar/Sidebar.tsx:790-814,1236-1241,1278-1287` | Project with 6+ threads. |
| SHELL-058 | With "show internal" on, internal/automated runs sit in a closed "Automated runs (N)" subgroup per project (open if it holds the open thread; persisted). | `components/sidebar/Sidebar.tsx:672-685,1271-1293` | Enable filter. |
| SHELL-059 | Empty expanded project: "No threads" or "Folder not found". | `components/sidebar/Sidebar.tsx:1273-1277` | Added empty folder. |
| SHELL-060 | Expanding linked sessions fetches them (newest first). While loading "Loading…", none "No linked sessions found.", errors toast. Expansion is not persisted. | `components/sidebar/Sidebar.tsx:1167-1213` | Click the child count. |

### 1.6 Sidebar: filtering

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-061 | Filter menu: Scope radio (All sessions / Verre only); Agents checkboxes (selected, having threads, or enabled and installed; with icons); "Show internal & automated runs", "Show archived", "Show hidden projects" (with hidden count); Sources in 2 columns (verre, desktop, cli, exec, ide, cloud, unknown). Toggles keep the menu open. "Clear filters" appears when anything is set. | `components/sidebar/Sidebar.tsx:854-974` | Toggle several. |
| SHELL-062 | The filter button is tinted primary while any filter or Verre scope is active. | `components/sidebar/Sidebar.tsx:875-895` | Set one filter. |
| SHELL-063 | Matching: scope Verre → source `verre`; selected agents; selected sources; internal hidden unless shown or source `exec` selected; catalog stubs hidden unless shown; disabled agents' history hidden (preference, default on) unless that agent is filtered; archived hidden unless shown; hidden projects hidden unless shown. Codex cloud, ChatGPT and remote-catalog threads are never listed (`state/threadState.ts:36-43`). | `components/sidebar/Sidebar.tsx:1030-1040,1079-1081`; `state/prefs.ts:420` | Disable an agent. |
| SHELL-064 | Filters persist. Changing "internal" or sources reloads the list from the core. | `state/store.ts:2594-2601`; `state/prefs.ts:85-97` | Watch `threads.list`. |

### 1.7 Sidebar: rows, states and context menus

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-065 | Fixed row heights: project 40, thread 37 (36 + 1 gap), show-more 29, empty 29, load-all 37, section 40, heading 32, subgroup 30. | `components/sidebar/Sidebar.tsx:106` | Measure. |
| SHELL-066 | Thread row: agent icon (60% opacity unless active, busy, unread, hovered or focused), truncated title (medium when active/busy/unread; italic when archived), context label (max 35% width), pin icon, linked count, status/time slot. Active row has a filled background (plus 1px ring in light). Start padding: 10px, 18px inside a project, 16px for a child, 24px for a child inside a project (children also get a corner arrow). Tooltip: title, or "title · cwd". | `components/sidebar/Sidebar.tsx:206-270,294` | Visual compare. |
| SHELL-067 | Clicking a row opens the thread. Clicking a child row opens its parent and shows the child in the drawer. | `components/sidebar/Sidebar.tsx:240-248` | Click a child. |
| SHELL-068 | Status slot priority: "Resuming session" spinner; else attention: running (spinning, info, "Working"), input (question, warning, "Needs input"), error (alert, error colour, "Failed"). The word shows only if the row is ≥20rem and has no context label. | `components/sidebar/Sidebar.tsx:81-104,315-319` | Narrow and widen sidebar. |
| SHELL-069 | Attention rules: awaiting_input → input; error with an unseen failure → error; running → running; an open question on a non-archived idle thread → input. | `state/threadState.ts:16-34` | `state/threadState.test.ts`. |
| SHELL-070 | Otherwise: 6px blue "Unread" dot (if unread) and relative time. On hover/focus a root row swaps the time for an Archive/Unarchive button (no confirmation; Enter/Space work; does not open the thread). | `components/sidebar/Sidebar.tsx:320-343` | Hover, Tab. |
| SHELL-071 | Linked-count control: button with chevron and count, shown on hover/focus/coarse or while open; click or Enter/Space toggles without opening the thread. Child rows with their own children show a static count. | `components/sidebar/Sidebar.tsx:271-300` | Parent with children. |
| SHELL-072 | Relative times refresh every 30s: "now" (<45s), Nm, Nh, Nd (<7), Nw (<30 days), else short month and day. | `components/sidebar/Sidebar.tsx:980`; `lib/format.ts:12-25` | Wait. |
| SHELL-073 | Thread context menu, in order: "Mark as viewed" (unseen failure only); Rename; Pin/Unpin; Mark as read/unread (not for children or archived); Archive/Unarchive; [local with cwd: Open folder, Continue in terminal]; Copy as Markdown; Copy session id (native id); [remote: Copy resume command]; Copy folder path; Raw log (opens thread and raw drawer); Auto-deny tool requests after 2 min (checkbox); Release agent process or Resume session; Delete…. | `components/sidebar/Sidebar.tsx:139-204` | Right-click rows in each state. |
| SHELL-074 | Auto-deny appears only if the agent supports it and the thread is not archived and is live or resumable. | `components/ThreadMenuActions.tsx:69-83` | Compare agents. |
| SHELL-075 | "Continue in terminal" exists only for resumable threads whose agent declares a resume command. It releases a live session first (aborting on refusal), copies the command, opens a terminal in the folder, toasts "Resume command copied…" (or the command if copying failed). Ids with unsafe characters are double-quoted and escaped. | `components/ThreadMenuActions.tsx:44-51,85-106`; `lib/sessionManagement.ts` | Run it; `lib/sessionManagement.test.ts`. |
| SHELL-076 | "Release agent process" when live (success toast); "Resume session" when not live, resumable and not archived (success toast, row spinner). | `components/ThreadMenuActions.tsx:108-129`; `state/store.ts:2439-2450` | Toggle. |
| SHELL-077 | "Delete…" only if the client may manage the host; disabled with a second line "{agent} can't delete a single conversation" when unsupported. | `components/ThreadMenuActions.tsx:131-156` | Agent without delete. |
| SHELL-078 | Archiving toasts "Thread archived" with Undo; undo also restores a prior unread mark. | `components/ThreadMenuActions.tsx:53-67` | Archive an unread thread, undo. |
| SHELL-079 | "Copy as Markdown" toasts "Copied", "No messages yet." or the error. | `components/ThreadMenuActions.tsx:11-29` | Empty thread. |
| SHELL-080 | Project header: monogram (existing), folder icon ("Other folders") or folder-x (missing); name muted if missing or hidden (hidden monogram dimmed); tooltip is the path; pin icon; thread count only while collapsed; chevron rotates when collapsed. Click toggles. | `components/sidebar/Sidebar.tsx:460-512` | Visual. |
| SHELL-081 | Collapsed project dot: warning (input) > destructive (unseen failure) > info (running or unread). | `components/sidebar/Sidebar.tsx:1250-1258` | Collapse with activity. |
| SHELL-082 | On hover/focus/open menu (always on coarse) a real project shows "…" and "New thread in {name}" (existing folders; hidden on coarse), replacing pin, dot and count. | `components/sidebar/Sidebar.tsx:516-545` | Hover. |
| SHELL-083 | Project menu (right-click or "…"; none for "Other folders"): New thread; Pin/Unpin project; Hide/Show project; Archive inactive chats…; [local, existing: Open folder, Open terminal, Open in editor]; Copy folder path; Remove from Verre (destructive). | `components/sidebar/Sidebar.tsx:350-401` | Right-click. |
| SHELL-084 | Archive inactive chats: confirm dialog with "Up to N loaded idle threads can be archived." (idle/error, not live, not archived, not pinned, not internal, no open question, exact folder). Cancel/Archive; cannot close while running. Results: success toast with Undo; "no inactive chats"; failures toast with first error and Retry for the failed ids only. | `components/sidebar/Sidebar.tsx:409-445,546-565,1259-1268` | Run on a project. |
| SHELL-085 | Remove from Verre: no confirmation; success toast says the folder is untouched. If sessions still point at it or the core is too old, a dialog explains and offers "Hide project". | `components/sidebar/Sidebar.tsx:447-456,566-589` | Remove a project with history. |
| SHELL-086 | Rename dialog: prefilled, autofocus; states whether the agent will show the name too; Enter/Save applies only if non-empty and changed (trimmed). | `components/RenameDialog.tsx:9-56` | Rename with two agent kinds. |
| SHELL-087 | Delete dialog: quoted title (wraps anywhere), agent-scoped consequences, count of linked sub-sessions from a preview call. Confirm disabled ("Loading…") until preview arrives; preview error shows with Retry; cannot close while deleting; failed delete re-previews; success toast. | `components/DeleteThreadDialog.tsx:11-65` | Delete a parent thread. |

### 1.8 Unread, notifications and badges

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-088 | A completion marks unread when the thread is root, not archived, not an excluded Codex cloud thread, and not visible (open and window visible). | `state/store.ts:525-551`; `state/threadState.ts:36-53` | Finish while elsewhere. |
| SHELL-089 | Unread clears on open, and on window focus or visibility for the open thread. "Mark as unread" on the open thread stays until the user leaves and returns. Archive and removal clear it. | `state/store.ts:563-579,585-606,1166-1178,1808-1812` | Mark the open thread unread. |
| SHELL-090 | Unread marks persist and are restored at start, including threads beyond the first page (up to 4 extra pages scanned). | `state/store.ts:788-816,838-864` | Restart with unread. |
| SHELL-091 | Alerts on completion, newly awaiting input, or new unseen failure (root threads), honouring per-event switches and "only in background". | `state/store.ts:520-561`; `state/threadState.ts:41-49` | Toggle settings. |
| SHELL-092 | Defaults: mode popups, sound `glass`, all three events on, background only, badge on, scope "attention", clear on thread open. Legacy `notificationsEnabled=false` maps to off. | `lib/notifications.ts:4-30` | Fresh profile. |
| SHELL-093 | Popup (host machine only, never a paired device): title = thread title, body "Finished" / "Needs your input" / "Failed", plus " · host"; click shows the window and opens the thread. | `state/store.ts:530-542`; `desktop:lib.rs:367-408` | Desktop app. |
| SHELL-094 | Chimes: two or three taps per event. glass: done 830.61→1108.73, input 1108.73×2, error 554.37→415.3 Hz; gap .11s, attack 3ms, partials (ratio, level, fade s) (1,.24,1.1)(2.32,.05,.5)(4.25,.018,.2). classic: 523.25→659.25 / 587.33→783.99 / 392→311.13; gap .095, attack 8ms, (1,.3,.265). marimba: 440→587.33→739.99 / 739.99×2 / 369.99→293.66; gap .1, attack 2ms, (1,.38,.5)(3.93,.06,.14)(9.24,.016,.05). Linear attack, exponential decay to level/10000. | `lib/notifications.ts:40-62,173-184` | `lib/notificationAudio.test.ts`; listen. |
| SHELL-095 | Chime timing: same kind debounced 400ms; a newer same-kind request supersedes; dropped after 1000ms; audio start budgets 500 then 400ms; a sleeping output device may delay up to 3s, else dropped; audio unlocked on first click/key. | `lib/notifications.ts:66-193`; `state/store.ts:1095-1097` | Test file. |
| SHELL-096 | Badge count: root threads needing input, plus (scope "attention") unread non-archived; deduplicated; tone "input" if any needs input, else "attention". Other hosts' counts are added. | `lib/notifications.ts:195-227` | `lib/notifications.test.ts`. |
| SHELL-097 | "Clear on window focus" drops unread from the badge after focus until a new unread arrives. | `state/store.ts:1064-1083,1166-1174` | Change setting. |
| SHELL-098 | Badge surfaces: desktop local window → core → OS badge (Windows taskbar overlay icon, macOS dock badge view, Linux count); browser → 64px favicon with "N" or "9+" in the tone colours, restoring the original at 0. | `state/store.ts:1078-1083`; `lib/notifications.ts:229-384`; `desktop:lib.rs:825-937`, `desktop:badge.rs` | Unread in desktop and browser. |
| SHELL-099 | Web push (paired browsers): blockers `needs-https`, `install-first` (iOS not installed), `unsupported`, `blocked`. Enable registers the worker, asks permission, replaces a subscription with a stale key and sends translated labels. Language change and reconnect re-sync; a lost permission unsubscribes. | `lib/push.ts:12-99`; `state/store.ts:1194-1200,1204-1215` | Paired phone over HTTPS. |
| SHELL-100 | Push notification: one per thread (tag), re-alerts on replacement, icon `icon-192.png`; click focuses an existing window and opens the thread, else opens a window. | `public:sw.js`; `lib/pushWorker.test.ts` | Test file. |

### 1.9 Command palette

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-101 | Modal at 12vh from the top, max width 36rem, max height min(34rem, 76vh), blurred backdrop, 150ms scale/fade. Autofocused input, "Esc" key cap (hidden on small). Query and selection reset on close. | `components/CommandPalette.tsx:152-158,509-545` | Open, type, close, reopen. |
| SHELL-102 | Empty query: "Recent threads" (8 newest root, non-archived, non-stub, visible; internal only if shown) then "Actions". | `components/CommandPalette.tsx:492-499` | Open. |
| SHELL-103 | Text query: full-text search after 120ms, limit 30, honouring hidden/internal filters; stale results ignored; Codex cloud and hidden-project hits removed. Search icon becomes a spinner. | `components/CommandPalette.tsx:140-184,211-223` | Type fast. |
| SHELL-104 | Result row: agent icon, title, context "agent · project or Quick chats · Archived", 2-line snippet with highlighted matches (HTML entities decoded), relative time. | `components/CommandPalette.tsx:105-118,194-210` | Search a word. |
| SHELL-105 | Opening a hit with a matched item also opens find-in-thread on that item, seeded with the quoted phrase, else the longest word. | `components/CommandPalette.tsx:78-82,186-191` | Search `"two words"`. |
| SHELL-106 | A leading `>` or `＞` filters actions only (every word must match title or keywords, keywords include Chinese) and lists matching themes. | `components/CommandPalette.tsx:140,480-491` | `>归档`. |
| SHELL-107 | Theme matching: name in any loaded language or id; leading word "theme/主题/…" alone lists all; ASCII needs ≥2 characters; paper words match the paper category; CJK input loads zh and zh-Hant names. Active theme marked "Current". | `components/CommandPalette.tsx:49-101,160-165,227-238` | `>paper`, `>主题`. |
| SHELL-108 | Actions in order: New thread; Toggle sidebar; Switch to {host} (each other machine, incl. this computer); Navigate back/forward (when possible); for the open thread: Changes, Raw log, Pin, Archive, Copy/Export Markdown (with loaded items), Open editor/terminal/folder (local with cwd), Resume session, Release process; then Settings; Theme: Light/Dark toggle; Browse themes. Shortcut hints shown where bound. | `components/CommandPalette.tsx:241-478` | Compare with and without a thread. |
| SHELL-109 | Archive from the palette toasts Undo, which does **not** restore the unread mark (differs from SHELL-078). | `components/CommandPalette.tsx:340-362` | Archive unread via palette, undo. |
| SHELL-110 | Selection: mouse move selects; ↑/↓ wrap; Enter runs (key repeat ignored); IME composition ignored; click runs; selected row shows ↵ and is scrolled into view. | `components/CommandPalette.tsx:502-507,527-560` | Keyboard navigate. |
| SHELL-111 | Empty list text: search error, else "Loading…", "No matching actions" or "No matching threads". | `components/CommandPalette.tsx:543-546` | Nonsense query. |

### 1.10 Right drawer (common)

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-112 | One drawer slot with kinds raw, changes, children, preview(cwd, path, line), side, child(thread, fromParent). Rendered only in the thread view; state survives leaving for other views (subject to SHELL-014). | `components/RightDrawer.tsx:28-82` | Open changes, visit settings, return. |
| SHELL-113 | Wide: inline column, default 480px, resizable 340–960 and at most 72% of the window, left-edge 4px handle, persisted, double-click resets to 480, width animates except while dragging. | `components/RightDrawer.tsx:21-57,83-97`; `state/prefs.ts:329-334` | Drag. |
| SHELL-114 | Narrow: overlay from the right, width min(100vw, 32rem), 40% backdrop (click closes), shadow, safe-area top, no resize. Slides in over 220ms. | `components/RightDrawer.tsx:60-68` | Narrow window. |
| SHELL-115 | Escape closes it when no palette, mobile sidebar, lightbox or overlay is open (and Escape did not stop a turn first). | `components/Shell.tsx:279-281` | Esc. |
| SHELL-116 | Drawer header: title-bar height, drags the window, keeps clear of caption buttons; its own width (excluding that inset) drives the fold rules below. | `components/drawer/DrawerHeader.tsx:5-17` | `chrome=windows`, narrow drawer. |
| SHELL-117 | Entry points: header linked-sessions pill (count, spinner if running; one child opens it, else list; click again closes), side-question pill (count, spinner), changes pill (file count and +/−, shortcut tooltip), thread menu "Raw log", palette, shortcuts, timeline child link (no back button), file links in Markdown (preview), `/btw` and "quote aside" (side). | `components/chat/ThreadView.tsx:276-345,526,620-622`; `components/chat/Items.tsx:468`; `components/chat/Markdown.tsx:275,286` | Exercise each. |

### 1.11 Linked sessions drawers

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-118 | List: "Linked sessions (N)" (max of loaded and reported), loading spinner, close; children oldest first. Empty: "No linked sessions found." | `components/RightDrawer.tsx:102-137` | Parent with children. |
| SHELL-119 | List row: agent icon, title, link confidence ("linked", "matched by prompt", "likely") only when no tool call id, outcome icon, relative time. Click opens the peek. | `components/RightDrawer.tsx:139-159` | Inspect. |
| SHELL-120 | Outcome icon: launch failed (tooltip with exit code) > child error > cancelled > running spinner > completed check > none. | `components/chat/ChildOutcome.tsx` | Failed sub-agent. |
| SHELL-121 | Peek: back to list (if opened from it), agent icon, title (fallback "Child session"), running spinner, "Open full" (label hidden below 17rem; closes drawer and navigates), close; body is the child's read timeline, subscribed while open. | `components/RightDrawer.tsx:164-211` | Open a child. |

### 1.12 Changes drawer

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-122 | Header: "Changes", branch with repo root tooltip (hidden below 16rem), Expand/Collapse all (2+ files), Refresh (spinner, disabled while running or no folder), close. | `components/drawer/ChangesPanel.tsx:331-365` | Open in a repo. |
| SHELL-123 | Opening or changing folder refreshes Git status and resets expansions and diffs. | `components/drawer/ChangesPanel.tsx:288-304` | Reopen after editing. |
| SHELL-124 | States: "This thread has no working folder."; first-load spinner; status error shown above the last known list (never as "clean"); "Working tree · N files"; "Working tree is clean." / "No edited files". | `components/drawer/ChangesPanel.tsx:367-438` | `drawer/changesStatus.test.tsx`. |
| SHELL-125 | When Git reports no files, files edited by this thread's own edit/delete/move calls (not failed) are listed with aggregated +/−, headed "Clean tree · Edited in this thread" or "Edited in this thread". | `components/drawer/ChangesPanel.tsx:55-92,403-431` | Non-repo folder. |
| SHELL-126 | File row: chevron, status letter M/A/D/R/U/? in colour with tooltip, muted truncated directory plus full name, +N/−N, full path tooltip; Enter/Space/click toggle. | `components/drawer/ChangesPanel.tsx:119-160` | Keyboard. |
| SHELL-127 | Row actions on hover/focus (always on coarse): "Mention in message" (resumable threads; appends `@path ` relative to the thread cwd, including `../`, and focuses the composer), "Copy path" (toast), open in editor (or copy path when not local). | `components/drawer/ChangesPanel.tsx:23-42,161-193`; `components/OpenFileButton.tsx`; `components/chat/Composer.tsx:168-178` | cwd a subfolder of the repo. |
| SHELL-128 | Expanded diff: spinner; error text; "Binary file; no text diff."; "No text changes to show."; diff view; truncation note. Omitted bodies offer a loader. | `components/drawer/ChangesPanel.tsx:197-226,414-428` | Binary and huge files. |

### 1.13 Preview drawer

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-129 | Header: file name (resolved path tooltip), size badge (hidden below 20rem), rendered/source toggle (Markdown and complete SVG; pressed state), Reveal in file manager (local), Open in editor (local, not exe/msi/dll/dmg/appimage/so/dylib/pkg/deb/rpm/iso), Copy path; below 16rem these fold into "More actions"; close. | `components/drawer/PreviewPanel.tsx:18,270-336` | Narrow the drawer. |
| SHELL-130 | Loading spinner; "Could not load this file." with the error and Retry. | `components/drawer/PreviewPanel.tsx:243-253,338-352` | Missing file. |
| SHELL-131 | A directory: local opens it in the file manager and closes the drawer; remote shows "This is a folder." | `components/drawer/PreviewPanel.tsx:259-263` | Click a folder link. |
| SHELL-132 | Source view: line numbers (not selectable), syntax highlight, wrap per code-wrap preference, target line marked and smoothly centred; a line request switches Markdown/SVG to source. | `components/drawer/PreviewPanel.tsx:156-234,281-283` | Link `file.md:20`. |
| SHELL-133 | Markdown rendered; truncated files show a sticky "Preview truncated at 256 KiB." | `components/drawer/PreviewPanel.tsx:355-371` | Large file. |
| SHELL-134 | SVG is sanitised (no script, foreignObject, iframe, object, embed, href) and shown as an image; click opens the lightbox. | `components/drawer/PreviewPanel.tsx:32-76` | Malicious SVG. |
| SHELL-135 | Raster image: fit to 75vh, click opens lightbox. Unsupported: the core's reason. | `components/drawer/PreviewPanel.tsx:373-403` | PNG, binary. |
| SHELL-136 | PDF: inline viewer; on coarse pointers, WebKitGTK or without a PDF viewer a card with "Download PDF" and (local) "Open in editor"; load error with Retry. | `components/drawer/PreviewPanel.tsx:21-30,78-154` | PDF on desktop and phone. |

### 1.14 Side-question drawer

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-137 | Header "Side question", Clear (only with content; disabled while pending), close. Empty text explains answers stay out of the conversation. | `components/drawer/SidePanel.tsx:49-68` | Open empty. |
| SHELL-138 | Questions as right-aligned bubbles (preserving newlines), Markdown answers, spinner or error per pending one; footnote when the agent answers without earlier side questions. Auto-scrolls to bottom. | `components/drawer/SidePanel.tsx:37-40,65-90,122-128` | Ask twice. |
| SHELL-139 | Input grows to 160px; autofocus with caret at end on fine pointers; disabled when unsupported; one question in flight; per-thread draft kept; clicking the arrow or Enter asks. | `components/drawer/SidePanel.tsx:30-47,91-117` | Switch threads and back. |

### 1.15 Raw log drawer

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-140 | Header "Raw log", subtitle "Wire traffic · env values masked", Refresh, "Copy all" (JSON lines of the **filtered** set; disabled when empty; label hidden below 17rem), close. | `components/RawLogPanel.tsx:84-114` | Filter then copy. |
| SHELL-141 | Filter chips All/spawn/sent/recv/stderr (pressed state) with "N lines". | `components/RawLogPanel.tsx:115-131` | Toggle. |
| SHELL-142 | Row: HH:MM:SS.mmm, coloured direction tag, selectable wrapped text, hover copy button. | `components/RawLogPanel.tsx:25-48` | Inspect. |
| SHELL-143 | Loads up to 2000 entries, reloads 150ms after item count or status changes, scrolls to bottom. Spinner; empty "No raw log. Logs are kept for 7 days…"; "Older entries were dropped…" when the first is not a spawn; errors toast. | `components/RawLogPanel.tsx:50-82,133-147` | Stream a turn. |

### 1.16 Hosts

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-144 | Host UI appears only with saved hosts (not on paired devices) or while showing a host. | `components/HostSwitcher.tsx:15-19` | No hosts: nothing shown. |
| SHELL-145 | Switcher: current name and chevron, dot if other machines wait (warning for awaiting, info for unread). Menu: radio "This computer" and hosts (address tooltip) with count badge or "Offline"; "Manage other hosts…" opens Settings → Remote. | `components/HostSwitcher.tsx:21-76` | Two cores. |
| SHELL-146 | Host tag: info pill with server icon and name, max 10rem; nothing on this computer. | `components/HostSwitcher.tsx:78-88` | Switch. |
| SHELL-147 | Refused host screen: unpaired → code input (autofocus) and Connect; version mismatch → "Open the host's page" (separate window or tab); both offer "Back to this computer". | `components/HostSwitcher.tsx:90-152`; `lib/desktopChrome.ts:161-165` | Revoke pairing. |
| SHELL-148 | Switching flushes prefs and drafts (waits at most 1.5s) then reloads, so no state crosses hosts. | `state/store.ts:1240-1250`; `api/hosts.ts` | Type a draft, switch, return. |
| SHELL-149 | Non-shown machines are watched: counts, unread, alerts, presence "not visible", catch-up after reconnect; removed hosts stop and their stored keys are deleted; removing the shown host returns home. | `state/hosts.ts:46-195`; `state/store.ts:1224-1234` | `state/hosts.test.ts`. |
| SHELL-150 | An unanswering shown host is diagnosed at most every 5s. | `state/hosts.ts:201-215` | Stop host. |
| SHELL-151 | A paired device that is asked for another host is redirected to its own machine. | `state/store.ts:1204-1213` | `?host=` on paired device. |

### 1.17 Updates

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-152 | First check 4.5s after the machine answers, then every 6h; 30min after a failure. Paired devices do not check their own machine; a managed host is checked. | `state/updates.ts:30-70` | `state/updates.test.ts`. |
| SHELL-153 | Info toast once per version for this computer, unless automatic self-update is on. | `state/updates.ts:72-77` | Mock. |
| SHELL-154 | Install with running work sets a confirm state (dialog lives in Settings); progress ends when the machine reports the new version; errors toast. | `state/updates.ts:79-114` | Test file. |
| SHELL-155 | Sidebar offers this computer's update first, else a host update that can auto-install. | `state/updates.ts:135-139` | Test file. |

### 1.18 Folder browser

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-156 | Top-anchored dialog: Up button (disabled without parent), mono path field (placeholder "Drives"; Enter opens), 320px list: drives at the root, folders clickable with chevron, files shown disabled. Spinner and "Empty folder" states. Errors toast. Reopens at the last listed folder. | `components/FolderBrowser.tsx:14-120` | Browse. |
| SHELL-157 | "Select folder" opens a typed-but-unopened path first and chooses only if it reads; disabled while loading or blank; late answers after close or a newer request are ignored. | `components/FolderBrowser.tsx:22-55` | `FolderBrowser.test.tsx`. |
| SHELL-158 | "System…" opens the OS folder dialog (local desktop only), starting at the current folder. | `components/FolderBrowser.tsx:57-58,122-140`; `lib/desktopChrome.ts:167-185` | Desktop. |

### 1.19 Toasts, clipboard and downloads

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-159 | Toasts: bottom centre (bottom right ≥640px), kind icon (error/success/info), optional action (runs and dismisses), close button. Max 4. Lifetime: 5.5s with action, 6s error, 3s otherwise. An identical error without action is not duplicated. Above dialogs. | `components/Shell.tsx:131-161`; `state/toast.ts:20-35` | Trigger errors. |
| SHELL-160 | Copy falls back to a hidden text area inside the current menu or dialog when the clipboard API is unavailable (plain HTTP). | `lib/utils.ts:19-39` | LAN over HTTP. |
| SHELL-161 | Saving files: name sanitised (reserved characters → `-`, Windows device names prefixed `_`, stem ≤140, `download` fallback). Desktop: native save dialog with type filter (md, pdf, images), ≤32 MiB, "Saved" toast. Browser: download link. | `lib/download.ts`; `desktop:files.rs:10,35-83` | Export names with `:`. |

### 1.20 Identity and formatting

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-162 | Agent marks for codex, claude, antigravity (PNG), devin, kiro, gemini, opencode, cursor, copilot, goose, cline, kimi, qwen-code, droid, amp, auggie, vibe, kilo, grok, deepseek, codebuddy, pi, trae, rovo, with per-mark colours and light/dark variants; unknown agents get a muted bot icon. | `components/AgentIcon.tsx:9-248` | Gallery screenshot. |
| SHELL-163 | Project monogram: first grapheme of the first letter/number run (NFKC, uppercased; "P" fallback) on a 15% rounded tile; colour = hash (`i*31 + codepoint` mod 16) of the lowercased name; CJK glyphs slightly smaller. | `components/ProjectMonogram.tsx` | Same names → same colours. |
| SHELL-164 | Verre mark: two offset circles, the lower one notched, upper at 52% opacity, in current colour. | `components/VerreMark.tsx` | Visual. |
| SHELL-165 | QR code: error correction M, margin 2 (4 where used in Settings), black on white, hard edges, rounded corners. | `components/QrCode.tsx`; `components/settings/SettingsView.tsx:1639` | Scan it. |
| SHELL-166 | Path keys: Windows paths are case-insensitive, `\\?\` and UNC prefixes and trailing slashes normalised; POSIX case-sensitive. Used for all project grouping. | `lib/format.ts:106-128` | `lib/format.test.ts`. |
| SHELL-167 | Other formats: clock HH:MM:SS(.mmm), start time (date unless today; year if different), duration (`Xs`, `Xm Ys`, `Xh Ym`), countdown `m:ss` rounding up, tokens (`k`, `M`), bytes (B/KB/MB/GB), `~` home paths, cwd-relative paths, version number extraction, context percentage. Dates use the UI language. | `lib/format.ts` | Test file. |

### 1.21 Window chrome per OS

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| SHELL-168 | Four chrome modes: `custom` (Windows), `overlay` (macOS), `native` (Linux), `web`. Maximized, fullscreen and tray-hidden state are pushed by the shell; maximized and fullscreen are re-read after a reload. | `lib/desktopChrome.ts:31-70,93-100,258-272`; `desktop:lib.rs:283-305,657-680` | Each OS. |
| SHELL-169 | Windows: frameless with shadow; own caption buttons top right (46px each, title-bar height, divider before them): minimize, maximize/restore (glyph and label follow state), close (hover `#e81123`, pressed `#f1707a`, white glyph). Not in the tab order; tooltips; above content and drawers. | `components/WindowChrome.tsx:15-54`; `desktop:lib.rs:283-288` | Windows. |
| SHELL-170 | Windows headers reserve 152px on the right (not the sidebar; not the thread header while a wide-screen drawer is open, where the drawer header reserves it). | `components/WindowChrome.tsx:90-108` | Open/close drawer. |
| SHELL-171 | macOS: hidden title, overlay traffic lights at x=16 centred in the 48pt strip (measured per OS release). Reserve 90px on the sidebar title row, and on main headers when collapsed or narrow; none in fullscreen or in drawers. Strip and inset stay in native points at any zoom. | `components/WindowChrome.tsx:95-108`; `index.css:46-51`; `desktop:lib.rs:289-297,551-585` | macOS, zoom in. |
| SHELL-172 | Frameless/overlay windows: empty areas of top bars drag; double-click maximizes. Controls (buttons, links, inputs, roles, `data-no-drag`) and portal content do not. Every view has a draggable strip. Open popups and dialogs disable drag regions so clicks dismiss them. | `components/WindowChrome.tsx:9-10,56-88,111-114`; `index.css:53-77` | Drag around header. |
| SHELL-173 | Linux and browser: no custom controls, no drag handlers, no insets. | `components/WindowChrome.tsx:74-77,95-108` | Linux. |
| SHELL-174 | Window: title "Verre" (side-by-side builds "Verre (tag)"), default 1280×820, minimum 900×600, centred; shown only after restore; stays hidden on login launch. Zoom above about 1.17 puts a minimum-width window into the narrow layout. | `desktop:lib.rs:203-251,269-275,334-337,462-470` | Launch. |
| SHELL-175 | Placement is saved 500ms after move/resize and on close; restored if a 100×32 title grip is on a screen, else recentred/clamped; maximized remembered; minimized and fullscreen not saved. | `desktop:placement.rs:10-18,81-180` | Move across monitors, restart. |
| SHELL-176 | Native theme and window background follow the app theme. | `desktop:lib.rs:338-352` | Switch theme. |
| SHELL-177 | Tray: icon (template on macOS), left click shows the window, menu Open/Quit in the app language. Showing unminimizes, focuses and reapplies the badge. | `desktop:lib.rs:171-180,939-996` | Tray. |
| SHELL-178 | Close: with "close to tray" hide the window and report hidden; otherwise close host windows and exit. Quit waits up to 3s for core shutdown. macOS dock click reopens. Second launch focuses the existing window (not for login launches); `--new-instance`, `VERRE_MULTI_INSTANCE` or a renamed binary run side by side. | `desktop:lib.rs:95-102,182-201,203-251,597-614` | Each setting. |
| SHELL-179 | External links and new windows open in the system browser; `javascript`, `data`, `vbscript`, `file` are refused. Host windows (1100×780, min 480×520, one per origin, HTTPS only) allow only http(s) out. | `desktop:lib.rs:306-326,1006-1011`; `desktop:files.rs:103-165` | Click sign-in URL. |
| SHELL-180 | If the core fails to start, an error window is shown. On Windows the microphone is pre-allowed for the app origin only. | `desktop:lib.rs:159-168,443-460,617-652` | Occupy the port. |

## 2. Performance optimizations already present

| ID | Optimization | Source file:line |
|---|---|---|
| SHELL-P01 | Sidebar virtualization: fixed row heights, prefix-sum offsets, binary search, 600px overscan, one translated block; stable scrollbar gutter. | `components/sidebar/Sidebar.tsx:106,687-773,843-852` |
| SHELL-P02 | Thread rows and project headers memoised; each row subscribes only to its own unread/attaching flags. | `components/sidebar/Sidebar.tsx:206-231,403` |
| SHELL-P03 | Context menu content is built only while open, so hundreds of rows stay cheap. | `components/ui/overlay.tsx:123-175` |
| SHELL-P04 | Grouping is memoised with a minute-resolution clock; relative times tick every 30s. | `components/sidebar/Sidebar.tsx:980,1008,1026-1165` |
| SHELL-P05 | Children are indexed only for expanded parents. | `components/sidebar/Sidebar.tsx:1178-1191` |
| SHELL-P06 | Paged loading: 500 root threads first, 200 per project on demand; children excluded from lists. | `state/store.ts:767-768,931-939,2493-2515` |
| SHELL-P07 | Worktree and Git status reads are capped (24 projects) and deduplicated in flight. | `components/sidebar/Sidebar.tsx:1015-1024`; `state/store.ts:1278-1279` |
| SHELL-P08 | Concurrent child fetches coalesce (one trailing reload); missing children are requested once. | `state/store.ts:941-1012` |
| SHELL-P09 | Stale list loads are dropped by generation; newer live summaries win; summaries merge in one state update. | `state/store.ts:585-606,771-866` |
| SHELL-P10 | Palette: 120ms debounce, limit 30, keyed results, 8 recents, lazy locale loading. | `components/CommandPalette.tsx:140-184,492-499` |
| SHELL-P11 | Changes: at most 4 diffs in flight with a queue and sequence cancel; per-item diff stats cached weakly. | `components/drawer/ChangesPanel.tsx:21,57-71,245-304` |
| SHELL-P12 | Preview: highlighter and DOMPurify load lazily; per-line highlight fallback capped at 4000 lines; blob URLs revoked, PDF fetch aborted. | `components/drawer/PreviewPanel.tsx:19,42,84-103,187-201` |
| SHELL-P13 | Raw log: memoised rows, 150ms debounce, 2000-entry cap. | `components/RawLogPanel.tsx:25,58-77` |
| SHELL-P14 | QR path merges horizontal runs; component memoised. | `components/QrCode.tsx:5-32` |
| SHELL-P15 | Badge updates skipped when `count:tone` is unchanged; host activity published only on change; host checks throttled to 5s. | `state/store.ts:1075-1077`; `state/hosts.ts:135-152,201-210` |
| SHELL-P16 | Chimes: shared audio start, debounce, stale alerts dropped. | `lib/notifications.ts:134-193` |
| SHELL-P17 | Sidebar and drawer: no width transition while dragging; collapsing content is clipped, not reflowed; persisted only on release. | `components/Shell.tsx:319-356`; `components/RightDrawer.tsx:50-68` |
| SHELL-P18 | Bounded UI state: 4 toasts, duplicate errors suppressed. | `state/toast.ts:20-25` |
| SHELL-P19 | Desktop recovery writes are debounced 350ms, serialised and flushed on blur/unload. | `state/store.ts:278-289,333-336` |
| SHELL-P20 | Hidden launch defers opening the last thread; presence lets the core skip refreshes for off-screen windows. | `state/store.ts:369-392,1253-1258` |
| SHELL-P21 | Locale load never blocks boot more than 500ms. | `main.tsx:16-23` |
| SHELL-P22 | Desktop WebView: 16 MiB HTTP cache cap, stale profiles removed after 14 days, placement writes settled 500ms. | `desktop:lib.rs:491-515`; `desktop:placement.rs:14,116-150` |

## 3. Provided for free by the browser or web stack

| ID | What the web stack gives | What native needs instead |
|---|---|---|
| SHELL-B01 | `focus-visible` rings only for keyboard focus (inset 2px on rows and buttons). | Track input modality and paint rings. |
| SHELL-B02 | Tab/Shift+Tab order from layout, `inert` collapsed sidebar, roving tab index in radio groups, Enter/Space activation of buttons. | A focus graph with skip, trap and roving support. |
| SHELL-B03 | Screen-reader semantics: names, `aria-current`, `aria-expanded`, `aria-pressed`, `aria-keyshortcuts`, `role=status/separator/radio/alert`, visually hidden titles. | AccessKit (or platform) tree with the same roles and labels. |
| SHELL-B04 | Base UI menus: arrows, Home/End, typeahead, Escape, outside click, focus return, collision-aware placement, scroll when taller than the window, checkbox/radio items. Context menus also close on scroll, resize and window blur. | Menu component with all of these, plus long-press and the Menu key / Shift+F10. |
| SHELL-B05 | Dialogs: focus trap, autofocus, focus restore, Escape, backdrop dismiss, stacking, portal above content. | Modal layer manager; also the "any overlay open" predicate used by shortcuts. |
| SHELL-B06 | Tooltips on hover and keyboard focus (400ms, instant within a group, none on touch), flipping; `title` attributes give native tooltips on truncated text. | Tooltip system covering both. |
| SHELL-B07 | Ellipsis truncation, 2-line clamp, `overflow-wrap:anywhere`, container queries (row ≥20rem; drawer header 16/17/20rem). | Text shaping with truncation and width-aware layout. |
| SHELL-B08 | Media queries: 48rem and 40rem breakpoints, `pointer: coarse/fine`, `hover`, safe-area insets, `100dvh`. | Window-size and input-type checks; safe areas only matter on mobile. |
| SHELL-B09 | CSS transitions: spinner rotation, status pulse (2s), drawer-in (220ms, cubic-bezier .32,.72,0,1), sidebar width 200ms, mobile drawer 250ms, dialog/menu scale-fade 100–200ms, press scale .97. Shell animations do not honour reduced motion (only the chat shimmer does). | Animation driver; honour the OS reduced-motion setting. |
| SHELL-B10 | Glass effects (backdrop blur and saturation), `color-mix`, soft shadows, theme variables, `.dark` class. | GPU blur or opaque fallbacks; token-based theming. |
| SHELL-B11 | Scrolling: momentum, 6px styled scrollbars, `scrollIntoView` (nearest; smooth centre), sticky footer, no overscroll. | Scroll container with scroll-to-item. |
| SHELL-B12 | Selection rules: chrome is not selectable, inputs and content are; selection colour; context-menu copy; text field editing, undo, clipboard keys and caret movement. | Selectable text widgets and full text editing. |
| SHELL-B13 | IME composition flags (`isComposing`, keyCode 229) keep Enter and shortcuts from firing mid-composition. | IME-aware text input; same guard. |
| SHELL-B14 | Layout-independent shortcuts from `event.code`; AltGr detection; OS key auto-repeat flag. | Physical key codes, AltGr and repeat handling. |
| SHELL-B15 | Form submission on Enter (rename, folder path, pairing, host code). | Explicit default actions. |
| SHELL-B16 | Web Audio synthesiser for chimes. | Audio output (for example cpal) with the envelopes of SHELL-094 and SHELL-095. |
| SHELL-B17 | Canvas favicon badge. | Not needed natively; use the OS badge renderer that exists in `desktop:badge.rs`. |
| SHELL-B18 | Service worker and Web Push. | Stays in the web client for paired browsers; the core keeps sending. A native client needs OS notifications instead. |
| SHELL-B19 | History API with popstate and browser back gestures. | Own navigation stack (SHELL-013). |
| SHELL-B20 | Page visibility and focus events. | Window focus, occlusion and tray-hidden events (drives unread, badge, presence, sign-in check). |
| SHELL-B21 | `localStorage`/`sessionStorage` (session token, last thread, drafts, nav maximum). | Native persistence; keys separated per host. |
| SHELL-B22 | Clipboard API, anchor downloads, `<a target=_blank>`. | Clipboard crate, save dialog, open-URL with the scheme block list. |
| SHELL-B23 | SVG rendering (marks, monogram, QR, mask), PNG/JPEG/GIF/WebP/AVIF decoding, data URLs. | Vector renderer and image codecs. |
| SHELL-B24 | Sandboxed SVG preview via DOMPurify; built-in PDF viewer. | SVG rasteriser with no scripts or external loads; PDF renderer or the existing fallback card. |
| SHELL-B25 | `Intl` dates, grapheme segmentation, Unicode normalisation and classes. | ICU4X or equivalent crates. |
| SHELL-B26 | Pointer capture for resize handles, resize cursors, pointer cursor on buttons. | Capture and cursor icons. |
| SHELL-B27 | Auto-growing textarea, password-manager/one-time-code hints, autocapitalise off. | Auto-size text box; hints are mobile-web only. |
| SHELL-B28 | Boot script paints the theme background before the app loads. | Set the window clear colour from the stored theme before first frame. |
| SHELL-B29 | macOS default app menu from Tauri (not overridden in `desktop:lib.rs`; inferred, confirm on a Mac): quit, close, hide, minimize, edit commands. | Build the menu explicitly. |

## 4. Keyboard shortcuts

`Mod` is Ctrl on Windows/Linux and ⌘ on macOS. Matching uses physical keys and requires the exact modifier set; on Windows/Linux any Meta chord is ignored. The global handler skips IME composition and already-handled events (`components/Shell.tsx:204`). Zoom keys match the typed character instead of the physical key.

### 4.1 Rebindable (Settings → Keyboard)

| Command | Default | Scope and conditions | Source |
|---|---|---|---|
| Search and commands (`palette`) | Mod+K | Global, also in text fields and over dialogs; toggles. | `lib/keyboard.ts:52-53`; `components/Shell.tsx:222` |
| New thread (`newThread`) | Desktop Mod+N; web Mod+Shift+O | Global. Uses the open thread's folder unless quick chat, temp or missing. | `lib/keyboard.ts:54-55`; `components/Shell.tsx:231-239` |
| Show/hide sidebar (`sidebar`) | Mod+B | Global. | `components/Shell.tsx:230` |
| Previous / next thread | Alt+↑ / Alt+↓ | Quiet; not in a select. Order: Active list, then all other listed root threads newest first; wraps. | `components/Shell.tsx:244-245`; `state/store.ts:1317-1340,1752-1760` |
| Navigate back / forward | Alt+← / Alt+→ | Quiet; not in a select. | `components/Shell.tsx:246-247` |
| Find in thread (`find`) | Mod+F | Thread view, palette closed. Seeds with a one-line selection ≤200 characters. | `components/Shell.tsx:223-226` |
| Quote selection | Mod+Shift+Q | Thread view, quiet. | `components/Shell.tsx:227-229` |
| Previous / next turn | Alt+Shift+↑ / Alt+Shift+↓ | Thread view, quiet. | `components/Shell.tsx:242-243` |
| Show changes | Mod+Shift+D | Thread view; toggles drawer. | `components/Shell.tsx:240` |
| Show raw log | Mod+Shift+L | Thread view; toggles drawer. | `components/Shell.tsx:241` |
| Go to message box | Mod+L | Quiet. | `components/Shell.tsx:248` |
| Stop running turn (`stop`) | Esc | Thread running or awaiting input, quiet. A binding without Mod/Alt works only with the composer focused. Queued messages return to the composer. | `components/Shell.tsx:214,220,249`; `state/store.ts:2234-2243` |
| Hold to talk (`voiceHold`) | Mod+Shift+M | While the composer voice button exists and no overlay is open. Tap starts/stops; hold and release (key or any modifier) transcribes. | `components/chat/VoiceButton.tsx:343-398`; `lib/keyboard.ts:188-197` |

Rebinding rules (`components/settings/SettingsView.tsx:2311-2356`, `lib/keyboard.ts:240-267`, `state/prefs.ts:617-629`):

- Click a binding, press keys. Esc cancels (for `stop`, Esc is recorded). Backspace or Delete turns the command off. "Reset to default" per row and "Reset all".
- Rejected: conflicts with another command; any Enter chord (message box); Mod+=, Mod+−, Mod+0 (zoom); Alt+1–9 (jump); chords without Mod or Alt (except Esc for `stop`).
- Display: macOS glyphs ⌃⌥⇧⌘ joined; elsewhere `Ctrl+Alt+Shift+Key`.

### 4.2 Fixed

| Key | Action | Scope | Source |
|---|---|---|---|
| Mod+= or Mod++ / Mod+− or Mod+_ / Mod+0 | Zoom in / out / reset | Desktop shells only | `components/Shell.tsx:253-269` |
| Alt+1…9 (top row) | Open the nth Active thread | Quiet; not in a select | `components/Shell.tsx:271-277` |
| Esc | Close right drawer | After stop; nothing else open | `components/Shell.tsx:279-281` |
| Mouse button 4 / 5 | Back / forward | No overlay, palette or lightbox | `components/Shell.tsx:283-289` |
| Esc | Close the top menu, popover, dialog, palette, lightbox or mobile sidebar | Overlay open | Base UI (`components/ui/overlay.tsx`) |
| ↑ / ↓, Enter, `>` prefix | Move, run, actions-only | Command palette | `components/CommandPalette.tsx:140,527-540` |
| Enter; Shift+Enter; Mod+Enter | Send per send-key setting: "Enter" (default) / "Enter for one line, Mod+Enter when multiline" / "Mod+Enter only". Shift+Enter is a newline, Alt+Enter never sends, Mod+Enter always sends. Coarse pointer: Enter is a newline. | Composer | `lib/keyboard.ts:269-276`; `components/chat/Composer.tsx:871-896` |
| ↑ / ↓, Enter or Tab, Esc | Move, accept, dismiss suggestions | Composer `@`/`/` popup | `components/chat/Composer.tsx:874-891` |
| ↑ / ↓, Enter | Move, pick | Model/option picker search | `components/chat/OptionPicker.tsx:236-247` |
| 1…9 | Choose permission option | Focus within the option row | `components/chat/Items.tsx:600-608` |
| 1…9 | Choose question answer | Focus within the question card, not in a field | `components/chat/QuestionCard.tsx:149-163` |
| Enter | Next/submit custom answer | Question free-text field | `components/chat/QuestionCard.tsx:313-317` |
| Enter / Shift+Enter / Esc | Next / previous match / close | Find bar | `components/chat/threadFind.tsx:289-298` |
| Double-click; Enter / Esc | Rename; save / cancel | Thread header title | `components/chat/ThreadView.tsx:232-254` |
| Esc / Tab | Hide quote bar / focus its first action | Text selected in timeline | `components/chat/SelectionActions.tsx:128-156` |
| ↑ / ↓ / Home / End, Enter or Space | Move, jump to turn | Turn rail focused | `components/chat/TurnRail.tsx:202-215` |
| Esc | Cancel recording or skip cleanup | Voice active | `components/chat/VoiceButton.tsx:331-341` |
| Space, Shift+Space, arrows, PgUp/PgDn, Home/End, ⌘↑/↓, Ctrl+Home/End | Scroll timeline; upward releases auto-follow, reaching bottom restores it | Not in fields or overlays | `components/chat/timelineScroll.ts:118-145`; `components/chat/Timeline.tsx:1765-1779` |
| Esc | End middle-click autoscroll | Timeline | `components/chat/Timeline.tsx:1766` |
| Ctrl/⌘+click | Open file link in editor | Markdown file links | `components/chat/Markdown.tsx:289-293` |
| Enter / Shift+Enter | Ask / newline (coarse: newline) | Side-question box | `components/drawer/SidePanel.tsx:104-110` |
| Enter / Space | Toggle row or inline button | Sidebar archive and child toggles, changes file rows, work log headers | `components/sidebar/Sidebar.tsx:287,323-329`; `components/drawer/ChangesPanel.tsx:146-151`; `components/chat/WorkLog.tsx:33-35` |
| ←/→/↑/↓, Home, End | Move and select (wraps) | Segmented controls | `components/ui/segmented.tsx:47-61` |
| ←/→/↑/↓, Home, End | Move selected point | Chart figure | `components/chat/ChartFigure.tsx:66-71` |
| Enter; ↑/↓ (±0.5); Esc | Commit; step; revert | Settings chat font size | `components/settings/SettingsView.tsx:2188-2205` |
| Enter (and Esc for device rename) | Commit (cancel) | Other settings inline fields | `components/settings/SettingsView.tsx:1082,1357-1360,1849` |
| Enter | Submit | Rename, folder path, pairing and host code forms | see SHELL-006, 086, 147, 156 |

## 5. Issues found while reading

These are current behaviours that the port should fix or copy on purpose.

1. **Function keys cannot be bound.** `lib/keyboard.ts:261` tests `/^fd+$/` (matches "fd", not "f5"); it was almost certainly meant to be `/^f\d+$/`. A bare F-key is rejected with "Add Ctrl or Alt". Present since commit `40cf567`.
2. **Previous thread from outside the list skips the last entry.** With no current thread in the order (index −1), Alt+↑ selects the second-to-last thread (`state/store.ts:1752-1760`).
3. **Palette archive undo drops the unread mark** (SHELL-109).
4. **"Copy all" in the raw log copies only the filtered lines** (SHELL-140).
5. **Drawer width is not recomputed on window resize alone**, so the 72% limit applies at the next re-render (`components/RightDrawer.tsx:21-36`).
6. **Changes rows on a paired device show two copy buttons.** The second is labelled "Copy folder path" although it copies the file path (`components/OpenFileButton.tsx`).

All six come from reading the code; the regex in item 1 was also checked in Node. None were reproduced in the running UI.

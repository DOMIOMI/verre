# Conversation rendering inventory (web UI to native port)

Scope: how a thread is rendered and interacted with in `apps/web`. Built by reading the sources; nothing was built, run or tested.

Path rules: a bare file name is in `apps/web/src/components/chat/`. Paths starting with `components/`, `lib/`, `state/`, `api/` or `index.css` are under `apps/web/src/`. Paths starting with `crates/` are from the repository root.

Verification: a named test means an existing test asserts the behaviour. Everything else is a proposed check, on a real thread or the web UI with `?mock=1` (`api/client.ts:7`). Mock fixtures do not cover every case. "Quirk" marks current behaviour that looks unintended; decide whether to copy or fix it.

Related areas not inventoried here: composer, question cards (`QuestionCard`), right drawer panels, sidebar.

## 1. Behaviours and interaction details

### 1.1 Thread view shell and load states

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-001 | Layout: header, scrolling timeline, then a non-scrolling bottom area (docked requests above composer) with bottom padding 0.75rem plus safe-area inset; right drawer sits beside the column. | ThreadView.tsx:120-182 | Manual: scroll history; composer and docked cards stay put. |
| RENDER-002 | Showing a thread retains it and opens it; leaving releases it. The last release closes the subscription on the next tick, so a remount in the same tick does not reopen. | ThreadView.tsx:71-83; state/store.ts:1906-1935 | Manual: switch threads quickly; watch `threads.open` / `threads.close` traffic. |
| RENDER-003 | Open failure with no thread data shows "not found", the RPC error message, Retry and "Back to list". | ThreadView.tsx:124-165 | Manual: open a deleted or unknown thread id. |
| RENDER-004 | "Back to list" navigates to the empty view (replace) and, below 48rem width, opens the mobile sidebar. | ThreadView.tsx:113-118 | Manual at narrow width. |
| RENDER-005 | A `disconnected` open failure shows "reconnecting" with spinner and retries automatically when the socket is open, at most 2 times; then "load failed, disconnected" with Retry/Back, and the remembered resumed thread is cleared. Retry and a successful load reset the counter. | ThreadView.tsx:56, 85-101, 134-149 | Manual: stop the core while opening a thread. |
| RENDER-006 | An `auth_required` failure (or message matching /authenticat/i) shows the agent's sign-in card instead of an error; finishing sign-in retries. A send that fails this way also shows the card above the composer, as does agent auth state `required`. | ThreadView.tsx:128-129, 599, 602, 623-628, 644-646 | Manual with a signed-out agent. |
| RENDER-007 | Before the summary is known, the header is bare: mobile sidebar button and a spinner (no spinner after failure). | ThreadView.tsx:122, 203-212 | Manual: slow open. |
| RENDER-008 | URL `?expand=children` opens the first child session drawer once after items load. | ThreadView.tsx:54, 103-113 | Manual: load a parent thread with that query. |
| RENDER-009 | Pending requests of the primary thread are removed from the timeline and docked above the composer: stacked, max height 55vh with own scroll, same max width as the chat column. | ThreadView.tsx:185-201; Timeline.tsx:279-285 | Manual: trigger two approvals; scroll history while they stay visible. |
| RENDER-010 | The child-session drawer reuses the same timeline without `isPrimary`/`dockRequests`: no find, turn rail, selection toolbar, outgoing bubble or branch-edit; pending requests render inline. Scroll, windowing and folding behave the same. | components/RightDrawer.tsx:209; Timeline.tsx:924-936 | Manual: open a child session with a pending approval. |
| RENDER-011 | Composer wiring owned by ThreadView: a synthetic `/btw` command is added when the agent supports side questions and has no `btw` of its own; it opens the side drawer and asks. A changed option is remembered per agent, real project folder and active model only if the agent accepted it. | ThreadView.tsx:582-642 | Manual: type `/btw question`; change model and start a new thread. |

### 1.2 Thread header

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-012 | Header is a window drag region (off while renaming). With integrated title bar and no drawer open, a 64px shrinkable drag grip is kept beside the title. | ThreadView.tsx:399-401, 456, 481 | Desktop: drag beside a long title. |
| RENDER-013 | Project button: agent icon, then attaching spinner or green live dot (hidden while renaming), then project label (max 9rem): "Quick chats", project name, or folder basename. | ThreadView.tsx:402, 457-472 | Manual: quick chat, project and unknown folder threads. |
| RENDER-014 | Its tooltip shows agent and model label, git branch with "worktree" badge, main repo path for a linked worktree, cwd with `~`, and "from {source}" for non-Verre sessions. | ThreadView.tsx:410-454 | Manual hover, including a worktree thread. |
| RENDER-015 | Source label: known origins map to names (`codex exec`, `Codex CLI`, `Claude Desktop`, ...); source `verre` gives "Verre"; `exec` gives the agent's exec command; an origin with capitals or spaces is shown as is; `unknown` gives the agent name; else "{agent} {source}". | sourceLabel.ts:4-31 | Unit test to add (none exists). |
| RENDER-016 | Git status and worktrees refresh when a non-quick-chat thread with a cwd is idle or errored. | ThreadView.tsx:416-421 | Manual: change a file during a turn; check the pill after it ends. |
| RENDER-017 | Child threads show a parent breadcrumb button (parent's icon and title, max 11rem) that navigates to the parent. | ThreadView.tsx:474-487 | Manual on a child thread. |
| RENDER-018 | Title: single line truncated; double-click renames inline (all selected). Enter or blur commits, Escape cancels; blank or unchanged is ignored; only the first of these events counts. | ThreadView.tsx:214-260 | Manual: each key path. |
| RENDER-019 | Pinned threads show a pin beside the title; non-resumable ones a "Read only" badge with tooltip (icon only below sm); archived ones an "Archived" badge. | ThreadView.tsx:490-505 | Manual on each thread state. |
| RENDER-020 | Side pill: count of side answers plus side questions, spinner while one is pending; toggles the side drawer; hidden at 0. | ThreadView.tsx:297-318 | Manual: ask a side question. |
| RENDER-021 | Sub-sessions pill: count = max(summary.childCount, known children), spinner if any child runs or awaits input; click opens the only child directly, else the list; click again closes; hidden at 0. | ThreadView.tsx:262-295 | Manual with 1 and 2+ children. |
| RENDER-022 | Changes pill: git changed files when the repo is dirty, else files edited by the thread; shows count and `+a −d` (stats hidden below sm); tooltip includes the shortcut (mod+shift+d); toggles the changes drawer; hidden at 0. | ThreadView.tsx:320-351; lib/keyboard.ts:74 | Manual: dirty repo, clean repo with edits, no edits. |
| RENDER-023 | "Open" menu (local desktop with cwd only): editor, terminal, folder. | ThreadView.tsx:353-378, 509 | Manual desktop and paired device. |
| RENDER-024 | More menu, in order: rename, pin/unpin, unread, archive/unarchive, resume command, fork (agent supports whole fork and thread resumable; disabled while busy), raw log with shortcut (mod+shift+l), open parent. | ThreadView.tsx:510-548 | Manual per capability. |
| RENDER-025 | More menu continued: copy Markdown and export Markdown (only if items exist; export errors toast), copy native session ID, copy folder path (both toast), auto-deny, connection, delete (opens dialog), then a text footer with source and `~` path. | ThreadView.tsx:549-579 | Manual. |

### 1.3 Copy and export of the whole thread

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-026 | Export/copy first pages back to the oldest item (500 per page, collapsed); a not-open thread is read without subscribing. It throws if a page does not move backwards rather than truncating silently. | lib/exportThread.ts:10-31 | Export a thread with more than 500 items; compare first message. |
| RENDER-027 | Markdown: `# title`, `> agent · cwd`, `## User` / `## {agent}` sections with consecutive same-role parts merged; images become `[image]`, files `@path`; answer text goes through the ref/citation/visualization rewrite (RENDER-154). | lib/exportThread.ts:77-112 | Unit test to add (none exists). |
| RENDER-028 | Export drops narration that precedes later work when a later answer exists in the same turn; unlike the timeline rule it ignores running and streaming state. | lib/exportThread.ts:33-75 | Compare export with the folded timeline. |
| RENDER-029 | File name: illegal characters to `-`, whitespace collapsed, leading/trailing dots, spaces, dashes trimmed, 80 chars, Windows device names prefixed `_`, fallback `conversation.md`. | lib/exportThread.ts:114-123 | Unit test to add: title `CON`, `a/b:c`. |
| RENDER-030 | Copy reports "empty" (nothing copied) when there is no user message or non-blank agent message. | lib/exportThread.ts:125-131 | Copy an empty thread. |
| RENDER-031 | Saving: desktop uses the native save dialog and toasts "saved" only if a file was written; web clicks a download link and revokes the URL after 30s. Names are sanitized again (stem max 140). | lib/download.ts:6-38 | Export in desktop (cancel and save) and web. |

### 1.4 Timeline rows: filtering, folding, grouping

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-032 | Agent messages and reasoning with blank text are hidden unless streaming. | Timeline.tsx:279-286 | Fixture with blank items. |
| RENDER-033 | A turn span starts at a user message whose turnId is new (or null) and ends at `turn_end`; steering messages of the same turn stay inside. | Timeline.tsx:113-138 | Steer a running turn. |
| RENDER-034 | Narration folding: an agent message that is not streaming and is followed by both later reasoning/tool work and a later non-blank message is folded. The last span is not folded while running and lacking `turn_end`. | Timeline.tsx:139-156 | No test (function is exported). Run a multi-step turn; narration folds on completion. |
| RENDER-035 | Foldable rows: folded narration, all reasoning, tool calls without child threads and not subagents, `info` notices, startup-config `warning` notices, resolved requests. Everything else stays visible. | Timeline.tsx:159-175 | Unit test to add over each item type. |
| RENDER-036 | Startup-config warnings are matched by substrings "unrecognized configuration setting", "Under-development features enabled:", "suppress_unstable_features_warning". | Timeline.tsx:101-107 | Fixture notice with each string. |
| RENDER-037 | Consecutive foldable items form one group (id = first item id). | Timeline.tsx:178-186 | Fixture. |
| RENDER-038 | A group of exactly one non-narration item renders as that item, without a wrapper. | Timeline.tsx:435-441 | Single tool call between messages. |
| RENDER-039 | While running, the last group is "live" if only same-turn steering messages follow it. | Timeline.tsx:187-200 | Steer while tools run. |
| RENDER-040 | Live group: collapsed row "Completed N steps" (plus red "K failed"), and the latest step always visible below it; each new step replaces the visible one. | Timeline.tsx:443-472 | Run a long tool turn. |
| RENDER-041 | Finished group summary, joined by " · ": "Worked · N steps", failed count, "Read N files" (read+search), "Edited N files (+a −d)" (edit+delete+move), "Ran N commands" (execute), "N web/MCP calls" (fetch+mcp); singular forms for 1. Quirk: "files" counts calls, not distinct files. | Timeline.tsx:354-391, 475-495; i18n en `group.*` | Fixture with one of each kind. |
| RENDER-042 | Group icon (layers) turns error-coloured if any step failed, so failure stays visible when the label truncates. | Timeline.tsx:393-410 | Narrow window with a failed step. |
| RENDER-043 | Groups start collapsed; expanded steps are indented with a left rule; narration inside is smaller muted text. Open state is per mounted row, so it resets when windowing unmounts the row or the thread changes. | Timeline.tsx:412-433 | Expand, switch thread, return. |
| RENDER-044 | Vertical spacing: before `turn_end` 6px; after `turn_end` or before a user message 24px; between two log rows/groups 0; log to non-log 8px; otherwise 16px. | Timeline.tsx:92-99, 258-271 | Screenshot comparison. |
| RENDER-045 | Each row and grouped item carries its item id (and a group its member ids) for anchoring, find, turn jump and visibility measurement. | Timeline.tsx:414-418, 604-613, 649 | Native equivalent: row-to-item map covering groups. |
| RENDER-046 | Calls still `in_progress` at or before the last `turn_end` of a thread that is neither live nor running are not shown as running (no spinner or shine). | Timeline.tsx:560-564, 574-577; threadContext.ts:8-12; Items.tsx:337-338 | Kill the agent mid-call, reopen the thread. |

### 1.5 Working, sending, empty and loading states

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-047 | "Working for {duration}" row (spinner, shine) appears only when status is `running`, nothing is being sent, the window reaches the tail, and the current turn has no visible live item (streaming text/reasoning, pending or in-progress call, pending request). | Timeline.tsx:203-209, 579-597, 664 | Observe gaps between tool calls. |
| RENDER-048 | Elapsed clock ticks each second; it starts from the turn's first user message timestamp if the client is local and that is within 1h of now (clamped to now), else from now. Kept per thread and turn across hide/show; dropped when the thread stops. | Timeline.tsx:76-86, 498-512, 1506-1511 | Switch away and back mid-turn; remote client. |
| RENDER-049 | Not loaded: centred spinner. Loaded and empty while running: working row. Empty otherwise: "No messages yet." Nothing at all if an outgoing message is shown and there are no rows. | Timeline.tsx:1917-1935 | New and empty threads. |
| RENDER-050 | Empty catalog stubs explain "ran on another machine" or "cloud catalog title only" (by origin) and show the preview in mono, break-all. | Timeline.tsx:1926-1933; state/store.ts:908 | Codex desktop/cloud catalog thread. |
| RENDER-051 | Outgoing bubble: the sent message (text plus image previews) appears at the end until the thread has a newer user message. | OutgoingMessage.tsx:11-32; state/store.ts:1447-1456; Timeline.tsx:1945 | Send on a slow connection. |
| RENDER-052 | Its status line reads "Waiting for the connection…", "Starting {agent}…" (agent not live) or "Sending…"; after 10s of starting a hint about hooks/MCP/slow network appears. Announced as `status`. | OutgoingMessage.tsx:9, 28-38 | Send to a cold agent; disconnect. |
| RENDER-053 | A delivered first message of a new thread is dropped after 5s even if the thread never shows it. | state/store.ts:1355, 2219-2223 | Code check. |

### 1.6 Scrolling, following and windowing

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-054 | Two modes: `following` (pinned to bottom, default on first visit) and `released`. "At bottom" means within 48px. | Timeline.tsx:61, 955-957 | Stream while at bottom and while scrolled up. |
| RENDER-055 | While following, any size change of content or viewport re-pins to the bottom (not while the scrollbar is being dragged). | Timeline.tsx:1645-1665 | Stream; resize window; load images. |
| RENDER-056 | Follow is released only by upward movement with user intent: wheel, touch, keys (320ms intent window), scrollbar drag, middle autoscroll or drag-selection inside. Layout-caused upward movement is re-pinned. | Timeline.tsx:62, 1082-1099, 1860-1876 | Fold/collapse content while following; then wheel up one notch. |
| RENDER-057 | Wheel: ctrl+wheel ignored (zoom); mostly horizontal or shift+wheel ignored; a nested scroller that can still move, or has overscroll contain/none, keeps the gesture. | Timeline.tsx:1687-1701; timelineScroll.ts:79-98 | Wheel over a long code/diff box at top, middle, bottom. |
| RENDER-058 | Touch: single finger only; needs 10px vertical travel and vertical > 1.2 x horizontal; nested scroller rules apply. | Timeline.tsx:63, 1703-1735 | Touch device or emulation. |
| RENDER-059 | Keys: up = PageUp, Home, ArrowUp, Shift+Space; down = PageDown, End, ArrowDown, Space; also Ctrl+Home/End and Meta+ArrowUp/Down. Ignored for defaultPrevented, IME, Alt, inputs, or any open dialog/menu/listbox. | timelineScroll.ts:60-61, 109-146 | Each key with and without a menu open. |
| RENDER-060 | Keys apply when focus is inside the timeline (and no nested scroller takes them), or on the page body for the last-touched timeline (the primary one by default). | timelineScroll.ts:64-72, 148-156 | Click in drawer timeline, press PageUp. |
| RENDER-061 | Tab moving focus within the timeline counts as upward intent, so focus-driven scrolling releases follow. | Timeline.tsx:1765-1772 | Tab to an off-screen button while following. |
| RENDER-062 | Scrollbar press is detected by the pointer being in the scrollbar gutter (16px for overlay scrollbars; left side in RTL). | timelineScroll.ts:62, 100-107; Timeline.tsx:1748-1751 | Drag the thumb during streaming; view must not snap back. |
| RENDER-063 | Middle click on non-link, non-button content with history above starts "autoscroll" intent; ended by Escape, a click outside, or another button. | Timeline.tsx:1737-1747, 1759-1767 | Windows middle-click autoscroll while streaming. |
| RENDER-064 | On pointer release, cancel or window blur: re-pin if still following; if the drag went down and ends within 48px, resume following. | Timeline.tsx:1673-1685 | Drag thumb to bottom. |
| RENDER-065 | On a page with no scroll range (scrollTop ≤ 1), an upward gesture itself releases follow and loads older history. | Timeline.tsx:1297-1305 | Short collapsed thread with more history; wheel up. |
| RENDER-066 | Released reader resumes following by moving down to within 48px, or a downward wheel/touch/key when within 2px of the bottom. With newer rows outside the window it pages newer instead. | Timeline.tsx:1163-1167, 1693-1699, 1879-1892 | Scroll up then back down. |
| RENDER-067 | "Jump to latest" pill, bottom centre, shown when loaded and not at bottom or newer rows exist; drops any history window, resets window and follows. | Timeline.tsx:1966-1983 | Scroll up; click. |
| RENDER-068 | Sending a message forces follow and scrolls to bottom, discarding a detached history window. | Timeline.tsx:1524-1533; state/store.ts:2129 | Send while reading old history. |
| RENDER-069 | Per-thread position memory (in memory only): follow flag, scrollTop, anchor item and pixel offset, window start. Returning restores bottom-pinned or the exact reading position. | Timeline.tsx:66-75, 1038-1054, 1539-1556, 1631-1643 | Scroll mid-thread, switch, return. |
| RENDER-070 | If the remembered anchor is not loaded, the window moves to it, or older pages are fetched (max 3); failing that, the saved scrollTop is used. | Timeline.tsx:64, 1557-1599 | Return to a deep position after the thread closed. |
| RENDER-071 | While released, if rows above the reader change height (turn folding, async render), scrollTop is corrected by the anchor row's movement when > 0.5px. Browser scroll anchoring is off. | Timeline.tsx:1615-1624, 1897 | Read old rows while the current turn completes. |
| RENDER-072 | Paging the window keeps the anchor row at the same pixel offset, laid out synchronously so continued scrolling is not pulled back. | Timeline.tsx:1031-1036, 1603-1612 | Fast-scroll up through a long thread; no jumps. |
| RENDER-073 | "Load older messages" button at top whenever rows exist above the window or on the server; disabled with spinner and "loading" label during a fetch. | Timeline.tsx:1016, 1900-1915 | Long thread. |
| RENDER-074 | Automatic older loading when released, heading up (or at least not down), within max(600px, 3 viewports) of the top, and not merely because a short page is at the bottom. | timelineScroll.ts:8-13, 29-41 | Test: timelineScroll.test.ts `shouldAutoLoadOlder` (5 cases). |
| RENDER-075 | A failed or empty older page stops auto-loading; the button retries. | Timeline.tsx:1231-1234, 1270-1274, 1903-1908 | Fail `threads.items`; observe no request loop. |
| RENDER-076 | "Load newer messages" button at the bottom of a detached history window. | Timeline.tsx:1946-1958 | Jump to an old turn in a >4000-item thread. |
| RENDER-077 | Automatic newer loading when released and heading down within the load-ahead distance, or when the window is shorter than the viewport. | timelineScroll.ts:17-27; Timeline.tsx:1286-1295, 1882-1884 | Test: timelineScroll.test.ts `shouldAutoLoadNewer`. |
| RENDER-078 | While following, if content is shorter than 2 viewports, up to 3 older pages are fetched without leaving follow mode; a failed or empty page ends the budget. | timelineScroll.ts:43-50; Timeline.tsx:1246-1268 | Test: timelineScroll.test.ts `shouldPrefillLatest`; open a tool-heavy thread. |

### 1.7 Turn rail (timeline minimap)

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-079 | Shown only in the primary view with ≥ 2 turns and at least 48px free left of the text. | TurnRail.tsx:13-18, 153; Timeline.tsx:1405-1410, 1963-1965 | Narrow and widen window; chat width setting. |
| RENDER-080 | Turns = loaded user messages (with last non-blank answer as reply) plus the core's `threads.turns` directory for unloaded history; previews collapse whitespace and cut at 160 code points with "…". | TurnRail.tsx:22-72 | Long thread; hover oldest strip. |
| RENDER-081 | One 2px strip per turn, 24px wide at x=16, spread evenly; rail height = min((n−1)×8px, max(4rem, 100% − 14.75rem)), vertically centred. | TurnRail.tsx:14-18, 162, 170-178 | 3 turns and 500 turns. |
| RENDER-082 | Strips of turns in view are darker; hovered strip and neighbours magnify (scale 100%, 66.7%, 41.7%, else 33.3%) with 150ms transition. | TurnRail.tsx:117-125, 215-232 | Hover. |
| RENDER-083 | Pointer move picks the nearest turn by Y (ignored while a button is held); leave or blur clears. | TurnRail.tsx:188-196 | Drag-select across the rail. |
| RENDER-084 | Hover card: prompt (one line, or "no text"), reply (3 lines), "i / n". | TurnRail.tsx:241-252 | Hover a turn with only images. |
| RENDER-085 | Click jumps: prompt lands 24px below the top, loading history if needed; follow resumes if that is the end. Pressing does not take focus or clear selection. | TurnRail.tsx:20, 187, 197-201; Timeline.tsx:1448-1475 | Click first and last strips. |
| RENDER-086 | Keyboard on the focused rail: focus preselects current turn; ↑ ↓ Home End move; Enter/Space jumps. | TurnRail.tsx:196, 202-214 | Tab to rail. |
| RENDER-087 | Previous/next chevrons above and below appear on hover/focus, with shortcut in tooltip. Previous is disabled on the first turn or above the first prompt; next is disabled on the last turn or at the very end. | TurnRail.tsx:91-95, 180-186, 233-239, 258-292 | Manual. |
| RENDER-088 | "Current" turn = first prompt in view, otherwise the turn being read. | TurnRail.tsx:74-89 | Unit test to add for `turnView`/`stepTarget`. |
| RENDER-089 | Alt+Shift+↑ / ↓ (remappable) steps turns when no overlay or command palette is open; works even when the rail is hidden for width. | lib/keyboard.ts:62-65; components/Shell.tsx:242-243; TurnRail.tsx:97-115 | Shortcut in narrow window. |
| RENDER-090 | Wheel over the rail scrolls the conversation (lines ×16, pages × viewport; ctrl ignored) and counts as user intent. | TurnRail.tsx:141-151; Timeline.tsx:1483-1504 | Wheel on the rail. |

### 1.8 Find in thread

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-091 | mod+F opens find (primary view), prefilled with the selection if ≤ 200 chars and single line; otherwise the previous query for this thread is kept. Disabled while the palette is open. | components/Shell.tsx:223-226; state/store.ts:2097-2101 | Select a word, mod+F. |
| RENDER-092 | A history search result opens the thread with find on the matching item and term. | components/CommandPalette.tsx:190 | Search from the palette. |
| RENDER-093 | Floating bar top right over the timeline, width min(22rem, 100% − 1.5rem), glass background; input is focused and selected on open and on each re-open. | Timeline.tsx:1828-1832; threadFind.tsx:192-195, 278-297 | mod+F twice. |
| RENDER-094 | Search runs in the core over the whole thread (`threads.find`), 120ms debounce, starting only once the timeline is loaded and restored; stale replies are dropped. | threadFind.tsx:219-261 | Search text in unloaded history. |
| RENDER-095 | While items change (streaming), results refresh at most once a second, keeping the active match and scrolling only if it changed. | threadFind.tsx:210-217, 224-246 | Find during a streaming reply. |
| RENDER-096 | Editing the query clears the palette-supplied target. Clearing it removes results and highlights. | state/store.ts:2103-2106; threadFind.tsx:221-227 | Manual. |
| RENDER-097 | Initial match: the target item, else the first at or after the current reading position, else the last. | threadFind.tsx:154-162; Timeline.tsx:1330-1335 | Scroll mid-thread and search a repeated word. |
| RENDER-098 | Counter "n/total"; "…" while searching; "No results" in destructive colour (also on request failure); `aria-live=polite`. | threadFind.tsx:250-258, 276, 298-303 | No-hit query. |
| RENDER-099 | Enter next, Shift+Enter previous, both wrapping; buttons disabled with 0 results; keys ignored during IME composition. | threadFind.tsx:263-269, 289-296, 304-313 | Chinese IME Enter must not step. |
| RENDER-100 | Escape or close button closes and returns focus to the thread's composer; pending reveals are cancelled. | threadFind.tsx:271-274; Timeline.tsx:1324-1328 | Manual. |
| RENDER-101 | Revealing loads through the match, moves the window, centres the match vertically (or the item if the range is not found), and releases follow; load errors toast. | Timeline.tsx:1337-1391 | Find a match thousands of items back. |
| RENDER-102 | A match inside a collapsed group opens the group (not the live group's visible step); a collapsed long user message expands. It re-opens only when find lands there again. Reasoning and tool rows do not auto-open. | threadFind.tsx:20-31; Timeline.tsx:431-434; Items.tsx:83 | Search folded narration and a long prompt. |
| RENDER-103 | Matching is literal, case-insensitive, non-overlapping; lowercase folding keeps string length (`İ`). Whitespace-only queries match nothing. | threadFind.tsx:42-67, 75-80 | Search `İ`, spaces. |
| RENDER-104 | Highlights cover only rendered user text and agent messages; a match may span inline styling but not block boundaries; icons, buttons (except file refs), KaTeX MathML and aria-hidden content are skipped. | threadFind.tsx:35-40, 68-111; Items.tsx:107, 219 | Search across bold; inside a code block header. |
| RENDER-105 | All matches get 30% warning background, the active one 70% with foreground text; repainted at most once per frame as content mutates; skipped silently if the Highlight API is absent. | threadFind.tsx:114-146; index.css:802-808 | Visual check while streaming. |
| RENDER-106 | The nth match inside an item is addressed by the server's per-item count, clamped to the number of ranges actually rendered (markdown syntax can make them differ). | threadFind.tsx:148-152; Timeline.tsx:1377-1378 | Search `**` or a link URL that is not rendered. |

### 1.9 Selection toolbar and quoting

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-107 | A floating toolbar appears for a non-blank, single-range selection wholly inside one agent answer of the primary timeline. | SelectionActions.tsx:27-40 | Select across two messages: no bar. |
| RENDER-108 | Buttons: "Quote" (resumable thread), "Side question" (agent supports it); no bar machinery when neither. | SelectionActions.tsx:54-56, 258-281 | Read-only thread. |
| RENDER-109 | Primary pointer down hides it; pointer up shows it on the next frame; keyboard/touch-handle changes and pointer cancel wait 250ms to settle. | SelectionActions.tsx:12-13, 96-122 | Drag select; Shift+arrows. |
| RENDER-110 | Placement: 6px below the last selected line, centred on its right end; else above the first line at its left; clamped 8px inside timeline and window; hidden if no room or the selection is scrolled out; follows scroll and resize. | SelectionActions.tsx:80-95, 123-127, 200-231 | Select at top/bottom edges and scroll. |
| RENDER-111 | Escape hides the bar (when focus is in timeline, body or bar); Tab moves focus into it, except from text inputs. | SelectionActions.tsx:128-160 | Keyboard only. |
| RENDER-112 | Pressing on the bar does not collapse the selection; the text is re-read at click time, and an invalid selection just closes the bar. | SelectionActions.tsx:233-239, 264-265 | Change selection then click. |
| RENDER-113 | Quote inserts a blockquote into the composer at the caret on its own paragraph with a blank line around it, caret after; clears the selection. | SelectionActions.tsx:240-243; lib/quote.ts:12-19 | Quote mid-draft. |
| RENDER-114 | Quote text: CRLF normalised, leading/trailing blank lines removed, `> ` per line, blank inner lines `>`, indentation and trailing spaces kept. | lib/quote.ts:3-8 | Unit test to add. |
| RENDER-115 | "Side question" puts the quote into the side input, then focuses it with caret at end. | SelectionActions.tsx:244-256 | Manual. |
| RENDER-116 | mod+shift+Q (remappable) quotes the current valid selection without the bar; blocked while overlays/palette are open. | SelectionActions.tsx:42-48, 183-198; lib/keyboard.ts:60; components/Shell.tsx:227-229 | Shortcut. |

### 1.10 User messages

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-117 | Right-aligned bubble, max 80% width; plain text (no markdown), whitespace preserved, long words break; text blocks joined with newline. | Items.tsx:141-143, 163-166; Items.tsx:107 | Paste markdown and long URL. |
| RENDER-118 | Text taller than 188px is clipped to 176px with a 28px bottom fade and "Show full message" / "Show less" (`aria-expanded`); re-measured on resize. | Items.tsx:76-121 | 8 vs 20 line prompts. |
| RENDER-119 | Images above the bubble, wrapping, right-aligned, max 160×224px cover-cropped; source is inline base64 or a URI only of scheme http(s), blob, data:image; others are dropped. Click opens lightbox. | Items.tsx:146-162 | Message with several images. |
| RENDER-120 | File attachments are chips (icon, truncated mono path) inside the bubble. Quirk: they render only when the message also has text. | Items.tsx:163-180 | Send a file-only message. |
| RENDER-121 | Actions row appears on hover or focus (always on touch): time HH:MM:SS (24h), copy (check for 1.2s), rewind files, edit (tooltips). | Items.tsx:181-212; lib/format.ts:27-36 | Hover, Tab, touch. |

### 1.11 Agent messages and reasoning

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-122 | Agent text renders as markdown with agent-only extensions (citations, visualizations); no bubble. | Items.tsx:215-224 | Manual. |
| RENDER-123 | Streaming with no text yet shows a pulsing block cursor. | Items.tsx:221 | First token delay. |
| RENDER-124 | While streaming, a 1s step-blinking caret follows the last paragraph or last (nested) list item. | index.css:457-474 | Stream a list ending in a sublist. |
| RENDER-125 | Reasoning row "Thinking" (shine) / "Thought", with a one-line truncated preview while collapsed, and a brain icon. | Items.tsx:246-279 | Manual. |
| RENDER-126 | Preview when done: whole text with `**` removed and whitespace collapsed. While streaming: last bold-only line, else last sentence of last paragraph (。！？ or `.!?`+space), including the previous one if under 12 chars. | Items.tsx:226-244 | Unit test to add. |
| RENDER-127 | Expandable only if a preview exists; shows markdown in a 24rem scroll box that follows the stream until the user scrolls more than 24px up; reopening re-follows. | Items.tsx:250-291 | Scroll inside a streaming thought. |
| RENDER-128 | Work rows show a timestamp on hover only (hidden below sm width). | Items.tsx:66-74 | Hover row. |

### 1.12 Work rows, tool calls, subagents, child sessions

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-129 | Row anatomy: ≥24px, 24px icon box aligned to text cap height, single-line truncated label, trailing items, chevron rotating 90° in 200ms; label text not selectable, details are. | WorkLog.tsx:6-73 | Visual and selection check. |
| RENDER-130 | Expandable rows are buttons: click, Enter or Space toggle; inset focus ring; `aria-expanded`/`aria-controls`. | WorkLog.tsx:23-43 | Keyboard. |
| RENDER-131 | Tool icon per kind (read, edit, delete, move, search, execute, think, fetch, agent, mcp, other); spinner while running; failed shows red icon, red label and ✕. | Items.tsx:52-64, 336-368 | Fixture of each kind/status. |
| RENDER-132 | Execute title: shell wrapper (pwsh, powershell, bash, sh, zsh, cmd with -Command/-c/-lc//c and optional -NoProfile etc.) removed with its outer quotes; first non-blank line plus " …" if more. | Items.tsx:294-313 | Unit test to add for `unwrapShell`. |
| RENDER-133 | Edit calls whose title has no path append up to 3 file names and "+N". Full raw title is the hover tooltip. | Items.tsx:306-319, 356 | Fixture editing 5 files. |
| RENDER-134 | Trailing: +/− line counts (also from omitted bodies), "Waiting" (pending), "Stopped" (cancelled), "exit N" (failed with code), ✕, time. | Items.tsx:321-330, 362-372; ChildOutcome.tsx:8-11 | Test: subagent.test.ts "still tells the row its changes and subagent" (counts). |
| RENDER-135 | Expandable only with content, input or output. | Items.tsx:345 | Empty call has no chevron. |
| RENDER-136 | Expanded content order: body loader if omitted, subagent steps, then content blocks (terminal, diff, text, image); a non-failed subagent with steps hides its content blocks. | Items.tsx:373-395 | Fixture. |
| RENDER-137 | Raw input/output hidden behind "Raw ({name or kind})"; reveals JSON blocks "Input · name" and "Output"; stays shown. | Items.tsx:396-408 | Manual. |
| RENDER-138 | Omitted bodies load when opened: spinner, or error text with Retry. | toolBody.tsx:10-34 | Open an old edit; fail the request. |
| RENDER-139 | Tool images render inline (max height 16rem) and open the lightbox. | Items.tsx:381-393 | Image tool output. |
| RENDER-140 | A nested-subagent call shows "Subagent" prefix and is never folded; while running and closed it appends the latest step (tool title or first text line). | Items.tsx:341-343, 357-360; subagent.ts:45-55; Timeline.tsx:167 | Test: subagent.test.ts "reads nested steps…". |
| RENDER-141 | Nested steps come from `output.subagentItems`; only non-blank messages/reasoning, tool calls and notices; malformed ones dropped; steps count as live only while the call is in progress. | subagent.ts:25-43 | Test: subagent.test.ts (3 `subagentItems` cases). |
| RENDER-142 | Nested steps list: bordered, max 24rem scroll, follows bottom until scrolled up > 24px; renders markdown, reasoning, nested tool rows, notices. | Items.tsx:419-455 | Long subagent. |
| RENDER-143 | Each child thread of a call has a capsule below the row: agent icon (from id prefix if unknown), "Delegated to {agent}", truncated title, outcome, "Inspect →"; click opens child drawer; highlighted/`aria-pressed` while open. | Items.tsx:412-414, 457-481 | Delegating run. |
| RENDER-144 | Outcome precedence: call failed (alert with "command failed · exit N" tooltip); child error; call cancelled (dashed circle); child running/awaiting or call running (spinner); call completed (check); else none. | ChildOutcome.tsx:17-41 | Unit test to add over the matrix. |

### 1.13 Plan, requests, notices

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-145 | Plan card: "Plan", "done of total done"; completed = green check + muted strikethrough; in progress = blue dot + medium weight; pending = dashed circle. Never folded. | Items.tsx:483-511 | Plan fixture. |
| RENDER-146 | Resolved request row: title (question title for questions) plus "Cancelled", "Auto-denied", "Answered: a, b" or "You chose: {label}"; cancelled, timed out or reject option in destructive colour. | Items.tsx:513-524, 551-570 | Approve, reject, let one expire. |
| RENDER-147 | Pending permission card: warning border, "Waiting for you", title, detail in mono pre-wrap box (max 10rem), option buttons; first `allow_once` option is primary. | Items.tsx:575-597, 615-620 | Trigger approval. |
| RENDER-148 | Countdown "Auto-denies in m:ss" updates each second to 0 when the request expires. | Items.tsx:526-545, 584-588; lib/format.ts:56-61 | Auto-deny enabled. |
| RENDER-149 | Keys 1-9 pick an option while focus is inside the option row (ignores repeat, IME, modifiers); key hints show only then and at ≥ sm; `aria-keyshortcuts`. | Items.tsx:598-622 | Focus a button, press 2. |
| RENDER-150 | Pending question requests render the question card. | Items.tsx:572-574 | See composer/questions inventory. |
| RENDER-151 | Notice row: icon and text colour by level (error, warning, info); single truncated line, not expandable, no tooltip. Quirk: a long notice cannot be read in full. | Items.tsx:629-642; WorkLog.tsx:52 | Long notice. |

### 1.14 Turn footer, fork and history editing

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-152 | A turn's copy text = all its settled, non-folded agent messages joined by blank lines, attached to `turn_end`. | Timeline.tsx:215-248 | Multi-message turn. |
| RENDER-153 | A turn closed by history without `turn_end` gets a copy-only footer under its last answer, unless anything in it is unsettled or it is the last turn while running. | Timeline.tsx:222-229, 655-659; Items.tsx:667-675 | Imported history thread. |
| RENDER-154 | Copy/export text rewrites `<ref_file>`/`<ref_snippet>` to code spans `path:a-b`, citations to `[sources]`, visualization markers to the path; fenced and inline code are left alone. | math.ts:134-158 | Unit test to add. |
| RENDER-155 | Footer shows: stop label if not `end_turn` ("Stopped", "Hit the output limit", "Refused", "Ended with an error" in red, others warning colour), copy response, fork, meta text. Hidden if all empty. | Items.tsx:697-744 | Stop a turn. |
| RENDER-156 | Meta text: model · effort only when changed from the previous turn, then duration, else tokens; if neither, model · effort. | Items.tsx:701-717; turnMeta.ts:6-25 | Test: turnMeta.test.ts "marks only a known change…". |
| RENDER-157 | Meta popover opens on hover (200ms) or click: model · effort; "Started {time} · took {duration}"; "Thought for {duration}" (min 1s); "{in} in · {out} out". Larger hit area on touch. | Items.tsx:700-713, 741-756 | Tests: turnMeta.test.ts "starts at the first message…", `startTime`, `recordedLabel`. |
| RENDER-158 | Formats: duration `42s`, `3m 5s`, `1h 2m`; tokens `950`, `1.2k`, `12k`, `1.5M`, `–` if unknown; start time adds date (and year) if not today. | lib/format.ts:39-69 | Test: turnMeta.test.ts `startTime`; lib/format.test.ts (partial). |
| RENDER-159 | Footer buttons at 60% opacity (75% on the last turn), full on hover/focus/touch; copy shows green check 1.2s. | Items.tsx:644-665, 725-739 | Visual. |
| RENDER-160 | Fork button: "Fork from here" at any turn with a native turn id if the agent forks at turns; else whole-thread fork on the last turn only. | Timeline.tsx:566-572; historyEdit.ts:8-13 | Test: historyEdit.test.ts `isNativeForkTurnId`. |
| RENDER-161 | History actions (edit, fork, rewind) require: resumable, not running/awaiting, empty queue, agent enabled, installed and error-free. | Timeline.tsx:520-545 | Queue a message; icons vanish. |
| RENDER-162 | Edit is offered only on turn-opening messages. Rollback (preferred) "Edit from here"; else branch at previous successful `turn_end` "Edit in new branch" (primary view only); first ever message "Edit in new chat". | historyEdit.ts:15-98; Timeline.tsx:546-558, 622-640 | Test: historyEdit.test.ts (`turnOpeners`, `resolveMessageEditActions`). |
| RENDER-163 | Edit dialog: per-action title/body/confirm; cannot be dismissed while busy; double submit blocked. Rollback needing a background release switches to a warning and destructive "Release and edit". | Timeline.tsx:685-775 | Edit with background work running. |
| RENDER-164 | After edit: the message returns to the composer (branch composer for fork), toast if images could not be restored, composer focused. "New chat" restores into a draft for the same project (quick chat: no project) and agent. | Timeline.tsx:690-734 | Each path with an image. |
| RENDER-165 | Rewind files dialog: dry run first if supported ("Checking checkpoint…"), then "Files to restore (N)" +ins −del, scroll list (max 12rem, truncated with tooltip), or "No files would change"; error/unavailable text with Close. | Timeline.tsx:798-920 | Claude thread rewind. |
| RENDER-166 | Rewind result: success toast and close; if links were skipped, stays open with a warning count; if not possible, shows the reason. | Timeline.tsx:824-838, 858-866 | Mock the three results. |

### 1.15 Markdown blocks and inline

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-167 | GFM with single newlines as line breaks. | math.ts:216-218 | Two lines without blank line. |
| RENDER-168 | Headings are demoted one level (h1 renders as h2, max h6); sizes 1.2em, 1.08em, then 1em, weight 600. | Markdown.tsx:526-530; index.css:490-513 | Render `#` to `######`. |
| RENDER-169 | Paragraph/list/quote/code/table margins 0.65rem; first and last child margins removed. | index.css:475-489 | Visual. |
| RENDER-170 | Lists: ordered keeps start number with tabular markers; nested ul uses circle; loose items render blocks, tight ones inline. | Markdown.tsx:558-575, 591-599; index.css:514-534 | `3.` start; loose vs tight. |
| RENDER-171 | Task items show a read-only checkbox without bullet. | Markdown.tsx:561-563; index.css:535-541 | `- [x] a`: exactly one box, no literal `[x]`. |
| RENDER-172 | Blockquote (recursive, 2px start rule), horizontal rule, bold (weight 650), italic, strikethrough. | Markdown.tsx:446-451, 554-557; index.css:578-595 | Nested quote. |
| RENDER-173 | Only `&amp; &lt; &gt; &quot; &#39;` are decoded; other entities appear literally. Quirk. | Markdown.tsx:505-508 | `&nbsp;`. |
| RENDER-174 | Raw HTML shows as literal text, but for `img`, `a`, `details`/`summary` (a bold title and its content, always open) and simple styles such as `b`, `kbd`, `sub`. A document also loses comments and layout tags and gets its `h1`–`h6`. | htmlMarkdown.ts; verre-client `html.rs` | `<script>`, `<b>`. |
| RENDER-175 | Pictures in a reply (`![]()` and `<img>`): a file on the host is drawn (max height 20rem on its own line, 10rem among words), opens the lightbox and has the file menu; one that cannot be read or is over 4 MB is its name, clickable. A picture on the web is never loaded: its name and host, clickable to the browser. | Markdown.tsx `Picture`; native `picture.rs` | Each kind; `![x](http://…)`: no request. |
| RENDER-176 | Unknown tokens fall back to their raw text. | Markdown.tsx:501, 585 | Also check whether `[id]: url` definition lines show. |
| RENDER-177 | Body text wraps anywhere when needed (long tokens never overflow). | index.css:450-452 | 500-char token. |
| RENDER-178 | Inline code: tinted rounded background, 0.85em, decoration repeated on each wrapped line fragment. | index.css:585-592 | Wrapping inline code. |
| RENDER-179 | Codex citation markers (agent messages) become superscript `[n]`, numbered by first appearance in the message, with source ids as tooltip and accessible label. | math.ts:329-355, 370-379, 417-430; Markdown.tsx:458-462 | Fixture with private-use markers. |

### 1.16 Links and file references

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-180 | Clickable web schemes are only http, https, mailto and `#`; `#` anchors are plain links with no matching targets. | Markdown.tsx:128-130, 469-478 | `javascript:` link is inert. |
| RENDER-181 | Web links open externally (no opener/referrer), show the URL as tooltip, underline on hover; label content never nests file refs or links. | Markdown.tsx:479-485, 356-358; index.css:542-549 | Click. |
| RENDER-182 | Web link context menu: URL header, "Open in browser", "Copy link" (toast). | Markdown.tsx:334-362 | Right-click / long press. |
| RENDER-183 | Bare URLs stop before CJK text/punctuation, backticks, quotes, braces, `\|`, backslash. | math.ts:171-197 | Test: math.test.ts "stops before CJK punctuation…". |
| RENDER-184 | Bare URL trimming: trailing entity and punctuation removed, unbalanced brackets removed, host validated (`www.` needs a dot and gets `http://`); emails become mailto. | math.ts:183-208, 222-240 | Test: math.test.ts "handles adjacent ASCII delimiters…", "preserves explicit Markdown links…". |
| RENDER-185 | Inline code becomes a file ref when it is ≤400 chars, not a URL, without `<>"\|*?` backtick `$`: Windows/UNC absolute (no ` -`), `~/`, Unix absolute with 2+ segments and file name or known root, or (with cwd) relative file with extension or Makefile-like name, not domain-like. | Markdown.tsx:137-202, 364-373 | Unit test to add (table of positives/negatives). |
| RENDER-186 | Line suffixes `:N`, `:N:C`, `:N-M`, `#LN`, `#LN-LM` set the target line. | Markdown.tsx:140, 146-152 | Same test. |
| RENDER-187 | Markdown links to `file://` (localhost, UNC, drive letters, percent-decoding, `#L`) or to local paths become file refs; an unresolvable non-web link renders as code text of its label. | Markdown.tsx:204-239, 376-386 | Each form. |
| RENDER-188 | `<ref_file file="…"/>` and `<ref_snippet file lines="a-b"/>` render as code labelled `name[:a[-b]]`; invalid line numbers (>1,000,000) dropped; URL schemes, NUL/newline and relative `..` paths are not clickable. | math.ts:96-132, 307-319; Markdown.tsx:388-411 | Unit test to add for `parseRefTag`. |
| RENDER-189 | Local desktop click, by `verre_proto::files`: text, code, pages and pictures open the preview drawer at the line; PDF, Office, audio and video open in the default program; directories and binaries are revealed in the file manager, scripts open as text; mod+click opens the editor at the line. `~` uses home; a relative path is the file the thread's agent worked on, else resolves against cwd. | lib/openWith.ts; components/FileMenu.tsx; verre-client `open_with.rs`; core `touched.rs` | Click each kind; agent in a worktree. |
| RENDER-190 | Network paths (`\\server\…`) are never touched on click: path is copied; actions only from the menu. | Markdown.tsx:284-289 | UNC ref. |
| RENDER-191 | File menu on links, pictures, step headers and changed files: full path header (truncated at the start), Preview, Open with default app, Open in editor, Reveal, Copy path, each only where it works. The preview title has the same as buttons. | components/FileMenu.tsx; verre-client `open_with.rs` | Right-click long path. |
| RENDER-192 | Remote client: click previews a previewable file of the project, otherwise copies the path; the menu offers only these two. | components/FileMenu.tsx | Paired browser. |
| RENDER-193 | File refs highlight on hover or while their menu is open; focus ring; link variant uses link colour and underline. Tooltip shows `path:line`. | index.css:550-577; Markdown.tsx:264-265 | Visual. |
| RENDER-194 | Text not from the user's threads can disable file refs. | Markdown.tsx:247-257, 601-621 | Release notes in settings. |
| RENDER-195 | Context menus (all of the above and math) open on right-click or long press at the pointer, and close on outside click, Escape, scroll, resize or window blur; 8px collision padding. | components/ui/overlay.tsx:127-174 | Open then scroll. |

### 1.17 Code blocks and highlighting

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-196 | Block header: language (or "text"), wrap toggle, copy (check 1.2s); header not selectable; body 0.9em, line height 1.55. | Markdown.tsx:17-64; index.css:601-612 | Manual. |
| RENDER-197 | Wrap follows the global "wrap code" setting (default on); the block toggle overrides it for that mounted block and looks pressed. Unwrapped blocks scroll horizontally. | Markdown.tsx:20-41; index.css:596-621; state/prefs.ts:435 | Toggle global and local. |
| RENDER-198 | Highlighting languages: bash, css, diff, go, ini, javascript, json, markdown, powershell, python, rust, sql, typescript, xml, yaml; aliases sh, shell, zsh, console, ps1, pwsh, toml, js, jsx, mjs, ts, tsx, rs, py, html, svg, yml, md, patch, jsonl. No autodetect; over 60,000 chars stays plain. | highlighter.ts:1-51 | One block per alias; 61k block. |
| RENDER-199 | Token colours differ for light and dark; comments italic. | index.css:721-800 | Theme switch. |
| RENDER-200 | Code shows plain first and recolours once the highlighter loads. | highlight.ts:5-28; Markdown.tsx:63 | First code block after launch. |

### 1.18 Tables

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-201 | Bordered rounded table filling the width, horizontal scroll when too wide, per-column GFM alignment, shaded header, row rules, cells top-aligned. | Markdown.tsx:80-106; index.css:644-657, 696-713 | Wide table. |
| RENDER-202 | Columns are at least 6em (CJK never collapses to one char per line); inline code in body cells never wraps. | index.css:649-655, 696-706 | CJK table with many columns. |
| RENDER-203 | Copy menu under the table (60% until hover): Markdown, CSV, rich table; check 1.2s. | Markdown.tsx:66-126 | Manual. |
| RENDER-204 | Copy serializers use rendered cell text with whitespace collapsed; Markdown escapes `\|` and keeps alignment; CSV uses CRLF, quotes as needed and prefixes `'` to formula-like non-numbers. | lib/markdownClipboard.ts:5-61 | Unit test to add: `=1+1`, `-5`, pipes. |
| RENDER-205 | Rich copy writes `text/html` plus Markdown `text/plain`; falls back to HTML source as text. | lib/markdownClipboard.ts:63-97 | Paste into Word and a text editor. |

### 1.19 Math

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-206 | Display math: `$$…$$` and `\[…\]` on own lines (≤3 leading spaces) or inline; inline math `\(…\)` and `$…$`. Unclosed delimiters stay text. | math.ts:210-214, 242-305 | Each form, streaming too. |
| RENDER-207 | `$…$` rejected if padded with spaces, ending in backslash, adjacent to ASCII alnum/`$`/`\` (or followed by `{`), numeric only, or digit-led prose without math symbols (currency). | math.ts:53-81 | Unit test to add: `$5 and $10`. |
| RENDER-208 | Math spans and ref tags are masked so `_`/`*` inside them do not start emphasis. | math.ts:160-169, 219-221 | `$a_1$ and $b_2$`. |
| RENDER-209 | A closed ```` ```math ```` fence renders as display math; unclosed remains a code block. | math.ts:381-395; Markdown.tsx:542-548 | Streaming fence. |
| RENDER-210 | KaTeX, no trust, errors or > 8,192 chars show raw source (display: shaded pre-wrap box). Raw is also shown until KaTeX loads. | mathRenderer.ts:4-29; Markdown.tsx:413-418; index.css:688-695 | Bad TeX. |
| RENDER-211 | Wide display math scrolls horizontally inside its own box. | index.css:662-670 | Long equation. |
| RENDER-212 | Selecting and copying rendered math yields the raw source (rendered glyphs unselectable); context menu "Copy LaTeX" copies the inner TeX. | Markdown.tsx:419-434; index.css:671-687 | Copy a paragraph with math. |

### 1.20 Mermaid

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-213 | A `mermaid` fence renders a diagram only after it is closed and the message is not streaming; until then highlighted source. | Markdown.tsx:549-551; MermaidBlock.tsx:82-84 | Stream a diagram. |
| RENDER-214 | Header toggles diagram/source (hidden while streaming) and copies source. The source view follows global wrap only. | MermaidBlock.tsx:139-172, 207-209; index.css:613-617 | Manual. |
| RENDER-215 | Errors show the message (fallback "Could not render diagram.") above the source; until first render the source reserves no height. | MermaidBlock.tsx:110-128, 175-181, 199-203 | Invalid syntax. |
| RENDER-216 | Links, images, zoom, auto direction off; SVG sanitized (no href/src, `a`, `image`, `foreignObject`, script, style). | MermaidBlock.tsx:38-46, 104-109 | Malicious label. |
| RENDER-217 | Diagram colours follow theme variables, scales down to width, centred; horizontal overflow scroll. | index.css:622-636; MermaidBlock.tsx:196-198 | Theme switch; wide graph. |
| RENDER-218 | Clicking opens it in the lightbox as a standalone SVG (theme variables and background inlined, max width removed), file name `diagram.svg`, URL revoked on close. | MermaidBlock.tsx:61-72, 183-195 | Open, download, copy. |

### 1.21 Visualizations and charts

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-219 | A Codex `visualize` marker (agent messages) with a `.html` path becomes a block with optional title (≤200 chars) and wide mode; bad JSON stays text. | math.ts:322-348, 357-369 | Fixture. |
| RENDER-220 | Only files inside the thread cwd auto-preview: relative or under cwd (case-insensitive on Windows); `.`/`..`/`.git` segments, `~`, drive/colon or POSIX-UNC escape show "outside workspace". | Visualization.tsx:9-24, 72 | Unit test to add for `relativeHtml`. |
| RENDER-221 | Loads only when not streaming and within 300px of view; shows "Loading…"; non-text or no charts: "can't be previewed offline"; truncated: 256 KiB notice; request failure: message plus Retry. | Visualization.tsx:28-37, 51-82 | Each failure. |
| RENDER-222 | Footer: clickable file ref, title, Expand (dialog, max-w 3xl or 5xl, 85dvh scroll; title or file name). | Visualization.tsx:83-101 | Manual. |
| RENDER-223 | HTML is not executed; only `script[type=application/json][data-viz-chart]` blocks are read, 1-8 charts total, any invalid one rejects all. | visualizationChart.ts:81-103 | Unit test to add. |
| RENDER-224 | Chart validation: line or bar, no series split or stacking, 1-8 unique measures, 1-500 rows, ≤128 unique columns, array or object rows, labels string/number, values finite or null with at least one number. | visualizationChart.ts:33-58 | Same test. |
| RENDER-225 | Y domain: bars or default includes 0; `yDomain` only if it covers data; flat data widened by 10% (or 1). Number format: decimal/percent, fraction digits 0-10, default max 2, locale-aware. | visualizationChart.ts:21-31, 59-78 | Same test. |
| RENDER-226 | Chart: title, description, 5 y ticks, plot height 162 (< 400px wide) or 196; x labels cut at 10 chars, thinned (~65px apart, not within 50px of the last). | ChartFigure.tsx:27-35, 42, 49-53, 78-93 | Narrow and wide. |
| RENDER-227 | Lines break at nulls; dots hidden when points are < 12px apart (except selected and isolated); bars grouped within 75% of the step; 8 series colours; dashed cursor line; selected bar opaque, others 72%. | ChartFigure.tsx:4-9, 94-117 | Sparse/dense data. |
| RENDER-228 | Selection (default last point): pointer hover/press picks nearest; Home/End/arrows step; slider semantics with value text; readout shows label and per-series value ("—" for null) in auto-fit columns (min 14rem). | ChartFigure.tsx:15, 36-39, 54-77, 119-127 | Mouse and keyboard. |

### 1.22 Diff, terminal, JSON, text blocks

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-229 | Terminal: `$ command` (wrapper removed, breaks anywhere, `$` unselectable), "exit N" (red if non-zero), output pre-wrap max 18rem scroll, pulsing cursor while running. | ToolDetails.tsx:14-37; Items.tsx:375-376 | Running and failed commands. |
| RENDER-230 | Diff header: path relative to cwd (truncated, full in tooltip), open button on hover/focus/touch, "new file", +N −M. A bare variant omits it. | ToolDetails.tsx:39-65 | New and edited file. |
| RENDER-231 | Diff body: one column +/− gutter (unselectable), add/delete/hunk backgrounds, syntax colour by file extension per line, wraps per global setting, max 24rem scroll in both axes; line numbers are not shown. | ToolDetails.tsx:66-97; index.css:637-643 | Long lines with wrap on/off. |
| RENDER-232 | Unified parsing: with no `@@` all lines are additions; `diff --git`/`---`/`+++`/`index` are skipped only outside hunks. | diffLines.ts:5-22 | Test: subagent.test.ts "shows changed lines that look like file headers". |
| RENDER-233 | Old/new diff: null old = all added; else line LCS; above 4,000,000 line pairs shows all removed then all added. | diffLines.ts:24-72 | Test: subagent.test.ts "counts lines the way the core does". |
| RENDER-234 | JSON block: uppercase label; objects pretty-printed and highlighted; strings plain pre-wrap; max 16rem scroll. | ToolDetails.tsx:100-114 | Manual. |
| RENDER-235 | Tool text: plain mono pre-wrap, max 16rem scroll (no markdown, no ANSI handling). | ToolDetails.tsx:116-118 | ANSI output. |
| RENDER-236 | Open-file button: local desktop with cwd opens editor (optional line), otherwise copies the path with toast; does not toggle the parent. | components/OpenFileButton.tsx:8-33 | Desktop and remote. |

### 1.23 Image lightbox

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-237 | Full-window modal (80% black, slight blur, 150ms fade, focus trapped); Escape, close button or background click closes. | components/ImageLightbox.tsx:91-99, 134-155 | Manual. |
| RENDER-238 | Fit (max 92vw × 86vh) or actual size with scrolling; toggled by clicking the image or the zoom button; zoom cursors; resets per image. No wheel zoom or drag pan. | components/ImageLightbox.tsx:56-59, 100-111, 146-163 | Large image. |
| RENDER-239 | Copy image converts to PNG; toasts if unsupported or failed; check 1.2s. | components/ImageLightbox.tsx:12-30, 61-74 | PNG, JPEG, and a Mermaid SVG (SVG decoding may fail; unverified). |
| RENDER-240 | Download rejects non-OK or non-image responses (toast); adds an extension from MIME type when the name lacks one. | components/ImageLightbox.tsx:32-48, 76-89 | Download each type. |
| RENDER-241 | Opening another image or closing revokes a temporary object URL. | state/store.ts:1739-1749 | Code check. |

### 1.24 Typography, theme, motion, selection

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-242 | Chat font family sans/serif/mono; size 11-24px in 0.1 steps (presets 13, 14 default, 15.5, 17); column automatic (46rem to 60rem), 60rem or full; code stays mono. | state/prefs.ts:287-299, 451-452, 500-502; index.css:445-456 | Each setting, including 15.5. |
| RENDER-243 | Gutter 12px, 20px from sm width; bottom padding 32px, top 16px. | index.css:28-33; Timeline.tsx:1899 | Resize. |
| RENDER-244 | Light/dark tokens for surfaces, status, diff and message colours. | index.css:146-240 | Theme switch screenshots. |
| RENDER-245 | Running labels shine (4.5rem highlight, 2.2s, 30 steps); off with reduced motion. Global "no transitions" class zeroes durations. | index.css:298-331 | Reduced motion on. |
| RENDER-246 | Selection tint 28% primary; chrome (buttons, headers, labels, kbd) unselectable, inputs and content selectable. | index.css:343-367, 403-405 | Select-all and drag over rows. |
| RENDER-247 | Thin 6px scrollbars with themed thumb; timeline keeps a stable gutter and does not chain overscroll. | index.css:406-424; Timeline.tsx:1897 | Visual; wheel at ends. |
| RENDER-248 | Tooltips appear above by default (6px offset) on hover/focus, never intercept the pointer. | components/ui/overlay.tsx:14-46 | Keyboard focus a button. |

## 2. Performance optimizations already present

| ID | Behaviour or interaction detail | Source file:line | How to verify |
|---|---|---|---|
| RENDER-P01 | Row windowing: 60 rows from the tail initially, 40 per page, at most 100 mounted. | Timeline.tsx:57-60, 989-1012 | Count mounted rows on a huge thread. |
| RENDER-P02 | The window counts rows after folding, so long tool runs cost one row. | Timeline.tsx:57, 279-297 | 1,000 tool calls. |
| RENDER-P03 | While following, the window snaps back to the tail instead of growing. | Timeline.tsx:998-1002, 1097, 1877-1878 | Long streaming session. |
| RENDER-P04 | Collapsed group contents are not built until opened; a live group mounts only its latest step. | Timeline.tsx:443-495 | Inspect tree. |
| RENDER-P05 | Tool details (diffs, terminal, JSON, nested steps) mount only when open; raw JSON only on demand. | Items.tsx:373-409 | Same. |
| RENDER-P06 | Core strips tool bodies > 1024 bytes from pages and events, sending file stats, exit code, subagent flag and a running subagent's last step. | crates/verre-core/src/collapsed.rs:9-65 | Inspect a page payload. |
| RENDER-P07 | Bodies load on demand, 4 reads at once, identical reads shared. | state/store.ts:495-498, 1985-2011 | Test: state/toolBodies.test.ts "reads a file's many edits…". |
| RENDER-P08 | Open reads 200 items; further pages 500, collapsed. | state/store.ts:489-490, 1855, 1946 | Network log. |
| RENDER-P09 | Core page byte budget 512 KiB (at least one item), limit default 200, max 2000. | crates/verre-core/src/sessions.rs:30, 1070-1089, 2673-2689 | Core tests near `PAGE_BYTE_BUDGET`. |
| RENDER-P10 | At most 4,000 loaded items; beyond that older pages form a detached 3,500-item window plus live tail; returning to latest drops it. | state/store.ts:491-493, 1949-1972, 2013-2055 | Page back far in a huge thread. |
| RENDER-P11 | Jumping (find, turn) fetches one page around the target ordinal, not the whole history. | state/store.ts:2064-2095 | Jump to the first turn. |
| RENDER-P12 | Older loads are cancelled if the reader turned back down or resumed following; single flight per direction; stale generations ignored. | Timeline.tsx:1191, 1224-1230; state/store.ts:1939-1953 | Flick up then down. |
| RENDER-P13 | Load-ahead distance max(600px, 3 viewports). | timelineScroll.ts:6-13 | Test: timelineScroll.test.ts. |
| RENDER-P14 | Prefill and anchor backfill are each capped at 3 pages. | timelineScroll.ts:43; Timeline.tsx:64 | Test: timelineScroll.test.ts `shouldPrefillLatest`. |
| RENDER-P15 | Row model memoized on (items, running, dock flag). Note: it is rebuilt over all loaded items on every streamed delta. | Timeline.tsx:984-987, 1014 | Profile streaming with 4,000 items; native should update incrementally. |
| RENDER-P16 | Turn metadata, edit actions, live-turn info and pre-observation ordinal are memoized. | Timeline.tsx:549-558, 564, 574-594 | Code check. |
| RENDER-P17 | Item components are memoized, so unchanged rows skip re-render. | Items.tsx:123, 215, 246, 332, 483, 547, 629, 667, 677 | React profiler. |
| RENDER-P18 | Markdown is lexed once per text value; math detection memoized; citation/ref passes skipped when no marker is present. | Markdown.tsx:601-616; math.ts:141-142, 417-418 | Code check. |
| RENDER-P19 | Streaming agent text and nested subagent steps use deferred values, letting stale renders be skipped. This is the only pacing: each `text_delta` updates the store immediately. | Items.tsx:216-217, 420; state/store.ts:618-626 | Flood deltas; native needs frame coalescing. |
| RENDER-P20 | Highlighter loads on first use (16 languages, 60k cap); code blocks, mermaid source and JSON memoize output. Diff lines are re-highlighted on each render of an open diff. | highlight.ts:5-28; highlighter.ts:45; Markdown.tsx:23-24; ToolDetails.tsx:47, 67-68, 102-103 | Profile; cache per line natively. |
| RENDER-P21 | KaTeX loads only when a message contains math; LRU of 512 results (failures cached), 8,192-char limit. | math.ts:21-51, 397-415; mathRenderer.ts:4-36 | Code check. |
| RENDER-P22 | Mermaid engine and sanitizer load lazily, each diagram type once; no layout while streaming. | MermaidBlock.tsx:13-36, 82-83 | Network/chunk log. |
| RENDER-P23 | Visualization file read, parser and chart code are lazy, triggered 300px before visibility, never while streaming. | Visualization.tsx:32-36, 51-70 | Chart far below view. |
| RENDER-P24 | Diff LCS guarded at 4M cells. | diffLines.ts:27-29 | 2,500-line rewrite in subagent.test.ts. |
| RENDER-P25 | Diff stats come precomputed for omitted bodies; inline bodies are re-counted on each row/group render (not memoized). | diffLines.ts:49-66; Items.tsx:321-322; Timeline.tsx:358-370 | Profile; cache natively. |
| RENDER-P26 | Find searches in the core: 120ms debounce, ≤1 refresh/s while streaming, highlight repaint once per frame. | threadFind.tsx:131-142, 210-217, 256 | Find during streaming. |
| RENDER-P27 | Turn/rail measurement is coalesced to one per frame and updates state only on change; older-turn directory fetched only when history is unloaded. | Timeline.tsx:1405-1442; TurnRail.tsx:46-62 | Scroll profiler. |
| RENDER-P28 | Selection bar repositions once per frame, after a 250ms settle for incremental selection. | SelectionActions.tsx:96-127 | Code check. |
| RENDER-P29 | Context menu content is built only while open. | components/ui/overlay.tsx:123-174 | Code check. |
| RENDER-P30 | One-second timers are isolated to the working row, outgoing bubble and pending request countdown. | Timeline.tsx:498-512; OutgoingMessage.tsx:14; Items.tsx:526-545 | Profile idle thread. |
| RENDER-P31 | Scroll writes are skipped under 0.5px; scroll listeners for input are passive; at-bottom state updates only on change. | Timeline.tsx:1025-1029, 1056-1065, 1785-1797 | Code check. |
| RENDER-P32 | Thread subscriptions are reference-counted and closed when no view shows them; scroll memory is a few numbers per thread. | state/store.ts:1906-1935; Timeline.tsx:74-75 | Memory after visiting many threads. |

## 3. Provided for free by the browser/CSS

| ID | Capability the native UI must rebuild | Source file:line (where relied on) | How to verify |
|---|---|---|---|
| RENDER-B01 | Text selection across inline runs, blocks and rows: drag, double/triple click, Shift-extend, auto-scroll while dragging, touch handles, select-all. | SelectionActions.tsx:32-40; index.css:403-405 | Drag from a paragraph through a table and code block. |
| RENDER-B02 | Copy shortcut and clipboard text/HTML of a selection, with block line breaks, table tabs, excluded chrome, and math as source. | index.css:343-367, 671-687; ToolDetails.tsx:20, 81 | Paste targets: plain editor and rich editor. |
| RENDER-B03 | Default context menu on text (Copy etc.); only links, file refs and math override it. | Markdown.tsx:296, 339, 421 | Right-click a selection. |
| RENDER-B04 | Clipboard write, including multi-format and PNG, with a fallback for insecure (plain HTTP) contexts that works inside menus/dialogs. | lib/utils.ts:19-40; lib/markdownClipboard.ts:83-91 | LAN HTTP page copy. |
| RENDER-B05 | Scroll containers: pixel wheel and trackpad inertia, touch panning, middle autoscroll, keyboard scrolling, thumb drag and track click. | Timeline.tsx:1835-1897 | Every input type. |
| RENDER-B06 | Nested scrolling and chaining rules for code, tables, math, diffs, reasoning, steps, docked cards. | timelineScroll.ts:79-98; index.css:596-599, 662-670 | Wheel through nested boxes. |
| RENDER-B07 | Scroll position clamping, focus-triggered scroll-into-view, and window-resize reflow keeping content reachable. | Timeline.tsx:1056-1065, 1765-1771 | Resize and Tab. |
| RENDER-B08 | Layout change and visibility notifications (ResizeObserver, IntersectionObserver, MutationObserver) driving pinning, collapse, charts, lazy load, highlights. | Timeline.tsx:1645-1665; Items.tsx:85-92; Visualization.tsx:57-65; threadFind.tsx:138-141 | Native layout events for each use. |
| RENDER-B09 | Reflow when async content changes size (images, fonts, highlight, KaTeX, Mermaid). | Timeline.tsx:1650-1661 | Image loading above a released reader. |
| RENDER-B10 | Line breaking: CJK between characters with punctuation rules, `anywhere`/`break-all`/`break-word`, pre-wrap vs pre, inline code decoration across fragments. | index.css:450-452, 585-592, 613-643 | Mixed CJK/Latin, long URLs. |
| RENDER-B11 | Ellipsis truncation, 3-line clamp, gradient fade mask, start-side truncation of paths. | WorkLog.tsx:52; TurnRail.tsx:247-248; Items.tsx:101; Markdown.tsx:300 | Narrow window. |
| RENDER-B12 | Bidirectional text and RTL runs (no per-message `dir=auto`; logical margins are used). | Markdown.tsx:300-301; timelineScroll.ts:105 | Arabic/Hebrew mixed text. |
| RENDER-B13 | Font fallback stacks (Inter, CJK UI fonts, emoji), ligatures off in code, `cv11`/`ss01`, antialiasing, tabular numerals. | index.css:79-83, 378-401 | Emoji, CJK, `!=` in code. |
| RENDER-B14 | Zoom: webview page zoom scales text, images and layout; ctrl+wheel/pinch are left to it. | lib/desktopChrome.ts:107-113; Timeline.tsx:1688 | 50%-200% zoom. |
| RENDER-B15 | DPI scaling and crisp vector icons/SVG. | index.css:341-342 | Mixed-DPI monitors. |
| RENDER-B16 | Table auto-layout from content with min widths and overflow. | index.css:644-706 | Uneven columns. |
| RENDER-B17 | Image decoding (PNG, JPEG, WebP, GIF animation, AVIF, BMP, ICO, SVG), data/blob/http sources, object-fit, alt on failure. | Items.tsx:157, 391; components/ImageLightbox.tsx:32-48 | Each format; broken URL. |
| RENDER-B18 | SVG rendering with CSS variables and text measurement (diagrams, charts). | MermaidBlock.tsx:48-72; ChartFigure.tsx:54-117 | Theme switch. |
| RENDER-B19 | Inert HTML parsing and SVG sanitizing. | visualizationChart.ts:82-84; MermaidBlock.tsx:38-46 | Hostile input. |
| RENDER-B20 | Links: hit testing per inline fragment, hand cursor, hover underline, focus and Enter, middle-click, opening in the system browser. | Markdown.tsx:356; index.css:542-549 | Wrapped link. |
| RENDER-B21 | Hover and group-hover reveals, focus-within, `focus-visible` rings, coarse-pointer always-visible variants. | Items.tsx:181, 726-731; WorkLog.tsx:41 | Mouse, keyboard, touch. |
| RENDER-B22 | Tab order and keyboard activation of every button, link and slider. | WorkLog.tsx:28-38; ChartFigure.tsx:56-74 | Keyboard-only pass. |
| RENDER-B23 | Accessibility tree: roles (button, search, slider, tooltip, status, alert, dialog), expanded/pressed states, live regions, hidden math source, hidden dialog titles. | threadFind.tsx:280, 298; OutgoingMessage.tsx:33; components/ImageLightbox.tsx:97 | Screen reader pass. |
| RENDER-B24 | IME composition awareness for shortcuts and inputs. | threadFind.tsx:290; Items.tsx:601; timelineScroll.ts:123 | CJK IME. |
| RENDER-B25 | Native hover tooltips from `title` on truncated text and links. | Items.tsx:356; ToolDetails.tsx:55; Timeline.tsx:910 | Hover truncated items. |
| RENDER-B26 | Modal dialogs, popovers and menus: focus trap and restore, Escape, outside click, collision-aware placement, stacking above content. | components/ui/overlay.tsx:55-79, 127-174; Visualization.tsx:92-101 | Menus at window edges. |
| RENDER-B27 | Locale formatting and Unicode casing/segmentation (dates, numbers, `toLowerCase`, code points). | lib/format.ts:27-44; visualizationChart.ts:26; threadFind.tsx:45-55 | zh and en locales. |
| RENDER-B28 | Responsive breakpoints, `vh`/`dvh`, safe-area insets, container queries. | index.css:31-33; ThreadView.tsx:170, 193; components/RightDrawer.tsx:202 | Phone-width window. |
| RENDER-B29 | Animations and compositing: transitions, keyframes, spinner/pulse, backdrop blur, `color-mix` tints, shadows, reduced-motion query. | index.css:298-331, 457-474; threadFind.tsx:281 | Visual comparison. |
| RENDER-B30 | Downloads and file save from in-memory data. | lib/download.ts:20-38 | Web export/download. |

## 4. Hardest items to reproduce natively

1. **Selectable rich text with browser-grade copy** (B01, B02, B10-B13). One selection must cross paragraphs, lists, tables, code, links and math, survive streaming and windowing, copy math as source, skip chrome, and shape CJK, bidi and emoji correctly. Find highlights (RENDER-104 to 106) and quoting (RENDER-107) depend on the same text model.
2. **Scroll follow and anchoring** (RENDER-054 to 078). The state machine separates user intent from layout-caused movement, over variable and late-changing row heights, a moving 100-row window, a detached history window and per-thread restore. Most of it has no test; only the load-decision functions do.
3. **Math and Mermaid** (RENDER-206 to 218). KaTeX and `pele` are JavaScript layout engines with HTML/SVG output. A native build needs replacement engines or an embedded renderer, and their coverage will differ.
4. **Markdown and highlighting parity** (RENDER-167 to 200). Behaviour comes from `marked` 18 plus custom CJK-aware autolinking, dollar heuristics, ref/citation/visualization markers and file-path detection, and from highlight.js grammars. Different Rust parsers will disagree on edge cases; port the rules with a shared fixture corpus.
5. **Find occurrence agreement** (RENDER-106). The core counts matches per item and the UI highlights the nth rendered one; a different text extraction can point at the wrong match.

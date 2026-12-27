# Inventory: input and turn control

Source: the web UI at commit `9633b22`, read in full for the assigned files and `state/store.ts`, plus the callers that wire them up. Nothing was built or run, so every behaviour here comes from reading the code and the existing tests.

Conventions:

- Paths are relative to `apps/web/src` unless they start with `apps/`.
- `smoke:N` is line N of `apps/web/scripts/smoke.mjs`, the browser test CI runs (`.github/workflows/ci.yml:106`). It drives the web UI, so the native app needs the same scenario rewritten.
- A test name in quotes is a Vitest case in the file named before it.
- "Check:" means no existing test covers the row.
- English UI strings are quoted from `i18n/en.ts`; every one of them is translated.

## 1. Behaviours

### 1.1 Message box and keyboard

| ID | Behaviour | Source | How to verify |
|---|---|---|---|
| INPUT-001 | One draft per key: the thread id, `new/<normalised cwd>`, or `new` for a quick chat. Switching threads or projects shows that key's text and images. | state/store.ts:115; components/chat/Composer.tsx:208 | smoke:356-371 |
| INPUT-002 | Box starts at one row, min height 3.25rem, grows with content up to 40% of the visible viewport height, then scrolls inside. No manual resize handle. | components/chat/Composer.tsx:330, 897 | smoke:1304 (16 lines stay ≤160px at 400px viewport) |
| INPUT-003 | Re-measuring pins the parent's min height first, so the timeline above does not jump while the box resizes. | components/chat/Composer.tsx:330-339 | Check: type and delete lines while scrolled mid-thread; scroll position stays |
| INPUT-004 | Text is 16px below 640px width (stops iOS focus zoom) and 14px above. | components/chat/Composer.tsx:897 | Check: computed size at 390px and 1440px |
| INPUT-005 | Placeholder is "Message {agent}…". A non-resumable thread disables the box with "Read-only history". New thread with no usable agent also disables it. | components/chat/ThreadView.tsx:634-635; components/chat/NewThread.tsx:418-420 | Check: open a non-resumable thread |
| INPUT-006 | Keys pressed during IME composition are ignored entirely (`isComposing` or keyCode 229): no send, no menu navigation, no Escape. | components/chat/Composer.tsx:872 | Check: with Pinyin/Japanese IME, Enter commits the candidate and does not send |
| INPUT-007 | Send-key setting `enter` (default): Enter sends, Shift+Enter or Alt+Enter adds a line. | lib/keyboard.ts:270; state/prefs.ts:443 | Check: unit-test the matrix of mode × modifiers × multiline |
| INPUT-008 | `mod-enter-multiline`: Enter sends only while the draft has no newline; after that it adds lines. | lib/keyboard.ts:270-275 | Check: same matrix |
| INPUT-009 | `mod-enter`: only Ctrl+Enter (⌘+Enter on macOS) sends. Ctrl/⌘+Enter also sends in the other two modes. The non-platform modifier (e.g. Ctrl on macOS) never sends. | lib/keyboard.ts:270-275 | Check: same matrix |
| INPUT-010 | On a coarse primary pointer (touch), Enter never sends and never accepts a suggestion; it adds a line, even with Ctrl/⌘. | components/chat/Composer.tsx:873 | smoke:1282-1287 |
| INPUT-011 | Escape closes an open `/` or `@` menu and is consumed, so it does not also stop the turn. | components/chat/Composer.tsx:887-891; components/Shell.tsx:204 | Check: running turn, open menu, Escape once: menu closes, turn continues |
| INPUT-012 | With no menu open, bare Escape stops the running turn only when focus is in the message box, and only if no dialog, menu, listbox or palette is open. The binding is remappable (`stop`). | components/Shell.tsx:209-220, 249; lib/keyboard.ts:80 | Check: Escape in box stops; Escape with focus elsewhere does not |
| INPUT-013 | `focusComposer` shortcut (Ctrl/⌘+L) focuses the box when no overlay is open. | components/Shell.tsx:248; lib/keyboard.ts:78 | Check |
| INPUT-014 | A digit typed in the box stays text; approval and question number shortcuts do not steal it. | components/chat/Items.tsx:598-608; components/chat/QuestionCard.tsx:149-163 | smoke:411-415 |
| INPUT-015 | Autofocus when a composer appears only if nothing else has focus and the pointer is fine (no on-screen keyboard popping up on phones). | components/chat/Composer.tsx:359-360 | Check |
| INPUT-016 | `focusComposer(key)` waits up to 5 s for that composer to mount and be enabled, then focuses with the caret at the end. | components/chat/Composer.tsx:150-166, 341-358 | smoke:563 |
| INPUT-017 | The box remembers its last caret and selection after losing focus (per draft key; reset when the key changes; reset to 0 on send). Inserts go there, else at the end. | components/chat/Composer.tsx:250-261, 586, 825-851 | Check: place caret mid-text, click a quote button, block lands at the caret |
| INPUT-018 | Inserting a block (quote) puts it on its own lines with a blank line before and after, leaves the caret after it, and focuses without scrolling the page. | lib/quote.ts:12; components/chat/Composer.tsx:263-276 | Check |
| INPUT-019 | A block sent to a draft whose composer is not on screen is appended to the stored draft. With several composers for one key, the newest mounted one takes it. | components/chat/Composer.tsx:134-148, 279-287 | Check |
| INPUT-020 | Quoting selected answer text turns each line into `> `, keeps indentation and inner blank lines (as `>`), trims leading/trailing blank lines. Shortcut `quoteSelection` (Ctrl/⌘+Shift+Q) or the selection bar; only a selection inside one agent answer qualifies. | lib/quote.ts:3; components/chat/SelectionActions.tsx:32-47, 183-197, 240 | Check: quote an indented code block |
| INPUT-021 | Closing Find returns focus to the thread's message box. | components/chat/threadFind.tsx:271-274 | Check |

### 1.2 Slash commands and @ mentions

| ID | Behaviour | Source | How to verify |
|---|---|---|---|
| INPUT-022 | A command menu triggers only when everything from the start of the draft to the caret is `/` plus non-space characters. | components/chat/Composer.tsx:36-39 | Check: `a /x` shows nothing |
| INPUT-023 | A mention menu triggers on `@` at the start or after whitespace, followed by no whitespace or second `@`. | components/chat/Composer.tsx:41-43 | Check: `a@b` shows nothing |
| INPUT-024 | The menu re-evaluates on every text change and caret/selection move, so arrowing out of the token closes it. | components/chat/Composer.tsx:825-843 | Check |
| INPUT-025 | Blur closes the menu after 120 ms; pressing a row does not blur the box. | components/chat/Composer.tsx:844-851, 760 | Check: click a row with the mouse |
| INPUT-026 | Command rows: substring match on the name, case-insensitive, agent's order, commands that leave the thread excluded; shows `/name` in monospace and the description or input hint. | components/chat/Composer.tsx:397-408 | Check |
| INPUT-027 | The command menu is hidden when nothing matches; the mention menu stays open showing "Files" / "No matching files". | components/chat/Composer.tsx:741-752 | Check both |
| INPUT-028 | Agent mention targets (skills, plugins, apps) are offered only if the agent has `mentionTargets`, there is a cwd and the box is writable. | components/chat/Composer.tsx:383-394 | Check with an agent without the capability |
| INPUT-029 | Target ranking: name starts with query or contains `:query` first, then by match position, then name. Max 30 with a query, 6 without. Groups ordered skills, plugins, apps. | components/chat/Composer.tsx:77-88, 410-421 | Check: port as a unit test |
| INPUT-030 | File rows come from `fs.find` (80 ms debounce, limit 30), shown under the targets: label is the base name, detail the path. | components/chat/Composer.tsx:363-381, 422-428 | Check |
| INPUT-031 | While the next file search is pending, old results are kept only if they still match the new query as a case-insensitive subsequence with `\` treated as `/`; results for another cwd are hidden. | components/chat/Composer.tsx:46-55, 424 | Check: type fast, no non-matching row flashes |
| INPUT-032 | Section headings appear whenever the row kind changes; each kind has its own icon. | components/chat/Composer.tsx:755-781 | Check |
| INPUT-033 | Menu sits above the box, full width, max height 16rem with scroll; the highlighted row is scrolled into view. | components/chat/Composer.tsx:431-434, 741-743 | Check with 30 rows |
| INPUT-034 | The highlight is tracked by row key, so it stays on the same item when results update; it returns to the first row when the trigger kind or query changes; hover moves it. | components/chat/Composer.tsx:429, 435-439, 761 | Check |
| INPUT-035 | Up/Down wrap around. Enter or Tab accept the highlighted row, with any modifier (Shift+Enter accepts too). | components/chat/Composer.tsx:874-886 | Check |
| INPUT-036 | With the mention menu open but empty, Enter falls through to normal send. | components/chat/Composer.tsx:874, 892 | Check |
| INPUT-037 | Accepting replaces only the trigger token with `/name ` or `@path ` (trailing space), keeps text after the caret, records a file path as mentioned, restores focus and caret. | components/chat/Composer.tsx:441-457 | Check |
| INPUT-038 | Add menu → "Mention file" inserts `@` (with a leading space if needed) over the selection and opens the menu. Shown only with a cwd and a writable box. | components/chat/Composer.tsx:469-476, 632, 915-921 | Check |
| INPUT-039 | Add menu → "Slash command" reopens an existing leading `/token`, else prefixes `/` and puts the caret after it. Shown only if the agent reports commands. | components/chat/Composer.tsx:478-482, 633, 922-928 | Check |
| INPUT-040 | "Mention" from the Changes drawer appends `@path ` to the thread draft, records it, focuses with caret at end. | components/chat/Composer.tsx:168-178; components/drawer/ChangesPanel.tsx:389, 412 | Check |
| INPUT-041 | On send, a mentioned path becomes a `file` block only if the text still contains `@path`; the text itself is sent unchanged. | state/store.ts:2137-2143 | Check: delete the `@path` text, inspect the RPC |
| INPUT-042 | A draft starting with a command that leaves the conversation (exact name, no leading space) shows "{command} starts another conversation…" and disables send. | components/chat/slashCommand.ts:7; components/chat/Composer.tsx:574-575, 673-683 | slashCommand.test.ts "tells a command that leaves the thread…" |
| INPUT-043 | A leading `/word` the agent did not report shows "{command} won't run here. The message will be sent as text…". Paths (`/usr/bin`), `/2024`, and `/` mid-text stay quiet. Matching is case-insensitive after trimming the start. | components/chat/slashCommand.ts:3, 14-22; components/chat/Composer.tsx:578 | slashCommand.test.ts "names a command the agent did not report", "stays quiet for reported commands…" |
| INPUT-044 | Native commands count as text (and warn) when the case differs, images are attached, or arguments are given to a command with no input hint. | components/chat/slashCommand.ts:20 | slashCommand.test.ts "only treats exact text-only native commands as actions" |
| INPUT-045 | That warning is suppressed while the command menu is offering completions and none equals the typed name. | components/chat/Composer.tsx:579-580 | Check |
| INPUT-046 | `/btw …` is offered (synthetic command) when the agent supports side questions and has no `btw` of its own. | components/chat/ThreadView.tsx:592-596 | smoke:596 |
| INPUT-047 | Sending `/btw` clears the draft, opens the side panel and asks the question (if any); it never enters the conversation. With images it is refused: "Side questions accept text only." | components/chat/Composer.tsx:29-31, 584-595; components/chat/ThreadView.tsx:620-623 | smoke:596-603 |

### 1.3 Attachments, paste and drop

| ID | Behaviour | Source | How to verify |
|---|---|---|---|
| INPUT-048 | Only PNG, JPEG, GIF, WebP. Another image type gets "Only PNG, JPEG, GIF and WebP images can be attached."; an untyped file is accepted if its extension matches. | api/attachments.ts:10; components/chat/Composer.tsx:90-94, 558-559 | Check: attach a BMP |
| INPUT-049 | Limits: 20 MiB per image and 24 MiB per message, checked before upload against images already in the draft. Over-limit images are skipped, the rest kept: "Images can be up to 20 MB each and 24 MB together…". | api/attachments.ts:8-9; components/chat/Composer.tsx:226-244 | smoke:815-820 |
| INPUT-050 | Agent without image input: picked/pasted images are refused with "{agent} does not accept images"; the add menu shows that hint but stays clickable. | components/chat/Composer.tsx:554-557, 913 | Check |
| INPUT-051 | Non-image files given to the browser page are refused: "Add other files from the desktop app…" or, when viewing another host, "Only images can be sent from this computer to {host}…". Images in the same batch still attach. | components/chat/Composer.tsx:549-553 | smoke:396-401 |
| INPUT-052 | Paste: clipboard image files, else image items, are attached and the default text paste is cancelled (text copied together with an image is dropped). | components/chat/Composer.tsx:852-863 | smoke:736-742 |
| INPUT-053 | Paste with neither image nor text asks the shell for the clipboard image (Linux WebKitGTK only); failure toasts "Could not read the image from the clipboard: {error}". | components/chat/Composer.tsx:864-869; lib/desktopChrome.ts:202-207 | Check on Linux |
| INPUT-054 | Web file drag over the composer highlights its border and ring; leave or drop clears it. Non-file drags do not highlight. | components/chat/Composer.tsx:721-740 | Check |
| INPUT-055 | Desktop drag/drop comes from the shell with absolute paths; the drop is accepted anywhere in the window and goes to the mounted composer, which highlights while dragging. A read-only composer ignores it. | components/chat/Composer.tsx:535-547; lib/desktopChrome.ts:215-251 | smoke:790-795 |
| INPUT-056 | Attach button: web opens a multi-select file input filtered to image types (the same file can be picked again); desktop opens the native multi-select dialog for any file. | components/chat/Composer.tsx:525-531, 989-999; lib/desktopChrome.ts:188-199 | smoke:796-798 |
| INPUT-057 | Desktop path handling: image paths (by extension) are uploaded by path when the agent takes images; all other paths, and images for agents that take none, are appended as `@path` mentions. | components/chat/Composer.tsx:484-523 | smoke:805, 832 |
| INPUT-058 | A too-large image path only toasts; it is not turned into a mention. Any other upload failure for an image path falls back to mentioning it (local host). | components/chat/Composer.tsx:507-521 | smoke:817 |
| INPUT-059 | On another host, paths are never mentioned: non-images toast "Only images can be sent…", failed images toast "Couldn't upload the image…". | components/chat/Composer.tsx:519-522 | Check with a second host |
| INPUT-060 | Image path for another host: the local core reads it, the bytes are sent to the shown host, and the temporary local copy is deleted. | api/attachments.ts:52-69 | Check with a second host |
| INPUT-061 | A picker or upload that finishes after the user navigated away writes to the draft it was started from. | components/chat/Composer.tsx:525-534 | smoke:799-805 |
| INPUT-062 | Thumbnails are 56px cover-cropped above the text, wrapping; 60% opacity and busy while uploading; grey placeholder while a restored image is being read back. | components/chat/Composer.tsx:786-805 | smoke:403 |
| INPUT-063 | Clicking a thumbnail opens the lightbox. | components/chat/Composer.tsx:794 | Check |
| INPUT-064 | Each thumbnail has a remove button; removal frees the local preview and deletes the upload from the core. | components/chat/Composer.tsx:804-813; state/store.ts:1481-1489 | Check: Settings → Storage shrinks |
| INPUT-065 | Images upload as soon as attached. A final rejection (too large, not an image) removes the thumbnail and toasts; a network failure keeps it and is retried on send. | state/store.ts:120-121, 2674-2683 | smoke:732-753 |
| INPUT-066 | A failed upload during send returns text and images to the box with "Couldn't upload the image. Check the connection, then send again." | state/store.ts:123-128, 2146-2150 | smoke:745-753 |
| INPUT-067 | Upload/read errors map 404 → gone, 413 → too large, 415 → not an image; requests time out after 10 minutes and carry the session bearer token. | api/attachments.ts:13-50 | Check: unit-test the mapping |

### 1.4 Send, stop, queue, steer and delivery

| ID | Behaviour | Source | How to verify |
|---|---|---|---|
| INPUT-068 | Send is enabled with non-blank text or an image, unless read-only, blocked, leaving-command, or a send from this draft is in progress. | components/chat/Composer.tsx:573-575 | Check: state matrix |
| INPUT-069 | Send tooltip is the block reason, else "Send", or while running "Send now" (agent takes mid-turn input) or "Queue message". The button shows a spinner while sending. | components/chat/Composer.tsx:1016-1033 | Check |
| INPUT-070 | While running, the stop button replaces send; with draft content both show. | components/chat/Composer.tsx:1004-1016 | smoke:407 |
| INPUT-071 | Sending clears the box at once and shows the message at the end of the thread with a status; the timeline jumps to the latest page. A second send of the same draft is ignored meanwhile. | state/store.ts:2114-2135 | Check |
| INPUT-072 | Text goes out exactly as typed (untrimmed), then images, then file blocks. A blank-only text is omitted. Nothing else is added (product rule 1). | state/store.ts:2136-2143 | Check: inspect RPC payload |
| INPUT-073 | Status under the outgoing message: "Sending…", "Starting {agent}…" (agent not yet live), or "Waiting for the connection…". | components/chat/OutgoingMessage.tsx:28-34 | Check each |
| INPUT-074 | After 10 s of starting, adds the hint about hooks/MCP/network and taking the message back. | components/chat/OutgoingMessage.tsx:9, 35-37 | Check with a slow fake agent |
| INPUT-075 | The outgoing copy disappears when the thread shows a newer user message, or 5 s after delivery. Messages sent into a running turn or queue get no copy once accepted. | state/store.ts:1355, 1448-1452, 2144-2145 | Check: no duplicate bubble (smoke:682) |
| INPUT-076 | While the send is pending and the connection is open, the stop button is "Take back": during upload it returns the draft immediately; after the request it calls `threads.cancelSend`, which does nothing once the agent has it. | components/chat/Composer.tsx:621-622; state/store.ts:2154-2170 | Check with a slow-starting agent |
| INPUT-077 | A message that did not go out returns to the box above anything typed since (blank line between, images and mentions merged). A user-initiated take-back shows no error toast. | state/store.ts:1465-1475, 2146-2150; state/draftStorage.ts:28 | draftStorage.test.ts "puts a returned message above what was typed since" |
| INPUT-078 | Every send carries a `clientMessageId`. An unchanged retry (same target) or a restored pending send reuses it with `recoverOnly`, so it is never delivered twice. Editing the draft makes a new one. | state/store.ts:1597-1608, 2627 | smoke:1373-1376 |
| INPUT-079 | A connection lost mid-send is retried automatically with `recoverOnly` once reconnected; the message stays on screen. | state/store.ts:1613-1623 | smoke:1331-1347 |
| INPUT-080 | `delivery_unknown` returns the message to the box with a warning banner "Verre could not confirm delivery…" (plus toast). | state/store.ts:1632-1643; components/chat/Composer.tsx:646-672 | smoke:1383-1388 |
| INPUT-081 | The banner's "Send anyway" drops the receipt and resends verbatim; disabled while sending or blocked. Its X, or any edit, dismisses the banner. | components/chat/Composer.tsx:654-670; state/store.ts:2630-2636, 2705-2720 | smoke:1394-1417 |
| INPUT-082 | Send failure needing sign-in (`auth_required` or "authenticat…") shows the sign-in card above the composer. | components/chat/ThreadView.tsx:597-602, 625-628, 644-646 | Check |
| INPUT-083 | Starting a new thread: if the user is still on that new-thread page, navigate to the thread; otherwise stay put and close the unused subscription. | state/store.ts:2212-2231 | smoke:1492-1502 |
| INPUT-084 | Queued messages list above the box: one truncated line each (whitespace collapsed, images as `[Image]`, files as `@name`, else "…"). | components/chat/Composer.tsx:635-642, 697-720 | smoke:427 |
| INPUT-085 | Row label is "Queued" while running and "Sends with next message" when the queue is held after the turn. | components/chat/Composer.tsx:705 | Check: force a queued send failure (core holds the queue) |
| INPUT-086 | X on a queued row ("Cancel and return to message box") takes it back above the draft and focuses the box; if the agent already took it, nothing returns. | components/chat/Composer.tsx:707-718; state/store.ts:2195-2210 | stopQueue.test.ts "does not return a message the agent already took" |
| INPUT-087 | Stop first takes every queued message back into the box in original order above the typed text, then interrupts. | state/store.ts:2234-2245 | stopQueue.test.ts "returns queued messages to the composer in order…" |
| INPUT-088 | Cancel and Stop (or double Stop) racing on one queued message return it once. | state/store.ts:1685-1698 | stopQueue.test.ts "returns a message once…" |
| INPUT-089 | A queued message that cannot be taken back does not prevent the interrupt. | state/store.ts:2237 | stopQueue.test.ts "still stops the turn…" |
| INPUT-090 | Stop also cancels a pending approval. | state/store.ts:2234-2242 (core behaviour behind `threads.interrupt`) | smoke:834-837 |
| INPUT-091 | Images returned from the queue or a rollback are rebuilt from their base64 data and re-uploaded; blocks without data cannot be restored. | state/store.ts:2644-2656 | Check: queue an image, press Stop, thumbnail returns |
| INPUT-092 | Requests made while disconnected wait in the transport and flush after reconnect; requests already in flight fail with `disconnected`. | api/ws.ts:101-133, 208-227, 249-258 | ws.test.ts "notifies open status before flushing queued requests…" |

### 1.5 Drafts

| ID | Behaviour | Source | How to verify |
|---|---|---|---|
| INPUT-093 | Drafts survive reload/restart: desktop shell writes them to the recovery file through the shell, the local browser to `localStorage` (key per host), a paired remote device to `sessionStorage` keyed by its session. | state/store.ts:316-350, 1392-1433, 1535-1586 | smoke:372-375, 1317-1325 |
| INPUT-094 | Local limits: 50 drafts, 256 KiB each, 1 MiB total (UTF-8 JSON bytes), most recently changed kept. A too-large draft is dropped without evicting others. | state/draftStorage.ts:1-24 | draftStorage.test.ts "keepRecentDrafts" cases |
| INPUT-095 | When the current draft cannot be kept, the box shows "This draft is too large to keep if Verre closes…"; it clears once it fits. Dismissible. | state/store.ts:1588-1595; components/chat/Composer.tsx:684-696 | Check: paste >256 KiB |
| INPUT-096 | Paired-device storage has no size caps; on a quota error the whole stored set is removed and the same warning shows. | state/store.ts:1536-1551 | Check |
| INPUT-097 | Stored per draft: text, mentioned paths, references to uploaded images, count of not-yet-uploaded ones, pending send receipt. Image bytes are never stored in the draft. | state/draftStorage.ts:52-78 | draftStorage.test.ts "keeps references to uploaded images…" |
| INPUT-098 | A restore where some images were not uploaded, or the core no longer has one, warns "The images in this restored draft were not kept…". Attaching an image clears it. | state/store.ts:1386, 2629, 2686-2696 | Check: delete the attachment file, reload |
| INPUT-099 | An image-only draft with an uploaded image is kept; mentions without text or images are not. | state/draftStorage.ts:62-70 | draftStorage.test.ts "keeps a draft that is only an uploaded image" |
| INPUT-100 | Malformed stored entries are ignored field by field; older formats still load. | state/draftStorage.ts:80-93 | draftStorage.test.ts "reads drafts saved before images were kept…" |
| INPUT-101 | A message still on its way is stored as a draft (joined with anything typed since) until delivered. | state/store.ts:1435-1440 | smoke:1364-1368 |
| INPUT-102 | A restored pending new-thread send stored under `new` is re-keyed to its project from the receipt target. Restoring never overwrites a draft already in memory. | state/store.ts:1370-1378, 1400, 1421 | smoke:1367-1372 |
| INPUT-103 | Changing project on the new-thread page moves the draft with it, unless a send is pending or the destination already has one; a stored destination draft is loaded instead and the source kept. | state/store.ts:2604-2621 | smoke:356-377 (no duplicate left) |
| INPUT-104 | Drafts, outgoing state, warnings and receipts of removed threads are deleted, including from storage. | state/store.ts:675-718 | Check: delete a thread with a draft |
| INPUT-105 | A remote device whose session is revoked drops all drafts and side drafts from memory and stops persisting. | state/store.ts:1116-1130 | Check: unpair while a draft exists |
| INPUT-106 | The desktop recovery write is debounced 350 ms, immediate on blur, page hide, unload, draft removal or pending send; write errors toast. | state/store.ts:278-288, 337-340, 1573-1578 | Check: kill the app 1 s after typing |

### 1.6 Composer controls

| ID | Behaviour | Source | How to verify |
|---|---|---|---|
| INPUT-107 | Add (+) menu: attach, mention file (`@`), slash command (`/`). Disabled when read-only; closing it returns focus to the box. | components/chat/Composer.tsx:901-933 | Check |
| INPUT-108 | Setting order is fixed for all agents: model, thinking level, primary mode (id containing permission/sandbox, else first mode), approval policy, then any other option currently on a danger value. The rest go to "More options", modes first. Options without choices are hidden. | components/chat/Composer.tsx:96-132 | Check: unit-test `partitionOptions` |
| INPUT-109 | Narrow row: non-model settings become icon-only from the last backwards. | components/chat/composerFit.ts:42-72 | composerFit.test.ts "turns settings into icons from the last one backwards" |
| INPUT-110 | Still too narrow: safe settings move into "More options" from the last backwards; an active danger setting is never hidden. | components/chat/composerFit.ts:66-72 | composerFit.test.ts "never hides an active danger mode", "moves safe settings…" |
| INPUT-111 | Then the model label truncates (down to 5.5rem), then becomes an icon, then the row wraps. | components/chat/composerFit.ts:73-77 | composerFit.test.ts "truncates the model label…" |
| INPUT-112 | The fit recomputes when the row or any single control changes width (label change, language, zoom). | components/chat/composerFit.ts:86-126 | Check: switch UI language at a tight width |
| INPUT-113 | "More options" popover: one labelled row per setting with full-width picker; description as tooltip on the label; width 20rem capped to the window. | components/chat/Composer.tsx:945-969 | Check |
| INPUT-114 | If changing a setting moves it out of the open popover (so focus is lost) or empties it, the popover closes and the box takes focus. | components/chat/Composer.tsx:607-619 | Check: pick a danger mode inside More options |
| INPUT-115 | Context chip (ring + "Context n%"): from used/window tokens capped at 100, else the agent's percent, else hidden. Warning tone ≥80, error ≥90. Focusable; tooltip shows token counts. Setting `composerShowContext` (default on). | components/chat/Composer.tsx:626-631, 1059-1100; lib/format.ts:136-139; state/prefs.ts:440 | format.test.ts "reads token counts, then a reported percentage…" |
| INPUT-116 | A second row under the box holds host/project/worktree (new thread) on the left and context/limits on the right; it wraps when narrow and is absent when empty. | components/chat/Composer.tsx:1038-1048 | Check at 360px |
| INPUT-117 | Picker label is the current choice (or the setting name); tooltip "name: value — description". Icon by category; the model picker shows no icon unless dangerous or icon-only. | components/chat/OptionPicker.tsx:21-26, 76-106 | Check |
| INPUT-118 | Danger choice: shield-off icon in warning colour on trigger and row. A non-default safe mode is visually emphasised. | components/chat/OptionPicker.tsx:81-106, 127 | Check |
| INPUT-119 | Danger detection: agent flag, or a governing option (mode/permission/approval/sandbox/autopilot/trust/safety/policy) with a known term; approval `never` and autopilot `on/true/enabled/always` count. | components/chat/optionChoices.ts:7-37 | Check: unit-test each term; keep in step with the core |
| INPUT-120 | Raw ids used as labels are shown as words (`acceptEdits` → "Accept edits"); common English setting words are translated; model names are never translated. | components/chat/optionChoices.ts:39-70 | Check |
| INPUT-121 | Choices sharing a " · Provider" suffix, or with a `group`, are grouped under headings with separators. | components/chat/optionChoices.ts:60-70; components/chat/OptionPicker.tsx:35-39, 118-135 | Check |
| INPUT-122 | Choice labels wrap to two lines; only a clipped one shows a full tooltip. Descriptions show under the label in the short menu. | components/chat/OptionPicker.tsx:41-55, 128 | Check with a very long model name |
| INPUT-123 | A menu on a danger value offers "Reset to default" (the default, else the first safe choice). | components/chat/OptionPicker.tsx:110-112, 138-146 | Check |
| INPUT-124 | A long menu opens scrolled to the current choice, centred. | components/chat/OptionPicker.tsx:152-168 | Check |
| INPUT-125 | More than 12 choices gives a searchable popover with the input focused; every space-separated term must match label, name, value or group. Empty result shows a message. | components/chat/OptionPicker.tsx:28, 108, 197-201, 252 | Check with 13+ models |
| INPUT-126 | Searchable list opens with the current choice active and ticked; typing resets to the first row and scroll top; Up/Down wrap and scroll into view; Enter picks; mouse movement moves the active row. | components/chat/OptionPicker.tsx:203-283 | Check |
| INPUT-127 | Changing a setting on a thread shows immediately; the agent's returned list replaces it unless newer options arrived; failure toasts and reloads the thread. | state/store.ts:2253-2267 | Check with a failing fake agent |
| INPUT-128 | An applied change is remembered for the agent (project cwd only for real projects). | components/chat/ThreadView.tsx:611-619 | smoke:473-480 |
| INPUT-129 | Memory rules: model and ordinary options per agent; thinking level per model; danger values per project (default) or global; choosing the default or leaving danger erases the stored value; invalid stored values are ignored. | state/prefs.ts:756-859 | Check: unit-test both scopes |

### 1.7 Rate limits

| ID | Behaviour | Source | How to verify |
|---|---|---|---|
| INPUT-130 | Source: live thread limits win over the stored agent snapshot, except when the agent uses the external feed, which also hides provider routing. | components/chat/RateLimits.tsx:22-30 | Check: unit test |
| INPUT-131 | Composer chip shows the two most used windows in the agent's order: short label, 20px bar (min 3px if >0), percent. Hidden with no limits or `composerShowLimits` off. | components/chat/RateLimits.tsx:115-119, 137-145, 187-200; components/chat/Composer.tsx:627-631 | smoke:408 |
| INPUT-132 | Short labels: "weekly"→7d, "daily"→1d, "5-hour"/"five_hour"→5h; grouped names keep the first word ("Gemini 5h") unless that collides. | components/chat/RateLimits.tsx:84-113 | Check: unit-test `shortLimitLabel` |
| INPUT-133 | Shows "left" (default) or "used" per setting. Warning tone at ≥80% used, error at 100%. | components/chat/RateLimits.tsx:32-59; state/prefs.ts:441 | Check |
| INPUT-134 | Tooltip lists every window with bar, both percentages, reset time, detail line, then source, snapshot age and "Routed via…". | components/chat/RateLimits.tsx:157-185 | Check |
| INPUT-135 | "resets in Xm/h/d" (minimum 1m), "Reset" once past; age "Updated just now" under 60 s; clocks tick every 30 s. | components/chat/RateLimits.tsx:61-82, 150 | Check: unit-test `formatSpan` |
| INPUT-136 | Sidebar gauge button (only if some installed agent has limits) opens an overview per agent with name, source/provider, age, all windows, agent count; scrolls past min(32rem, 70vh). | components/chat/RateLimits.tsx:206-276 | Check |

### 1.8 New thread page

| ID | Behaviour | Source | How to verify |
|---|---|---|---|
| INPUT-137 | Agent preselection: route/last used if enabled and usable; else first enabled signed-in; else first enabled; then the same among disabled. | components/chat/NewThread.tsx:39, 62-72 | Check: unit test |
| INPUT-138 | Agent menu lists enabled installed agents (else all enabled): name, short version, and one of error/"Unavailable" (disabled row), "Sign in required", "via provider · endpoint", account. | components/chat/NewThread.tsx:40-42, 492-549 | Check |
| INPUT-139 | Agent menu footer: "Refresh options" (when allowed), "Refresh agents" (spinner, disabled while loading), "Manage agents…". Empty list shows "Detecting agents…" or "No installed agents found". | components/chat/NewThread.tsx:516-573 | Check |
| INPUT-140 | Options reload on agent, version, sign-in, cwd, memory scope, retry or core change notice; late answers are dropped; spinner meanwhile. | components/chat/NewThread.tsx:192-225 | Check: switch agents quickly |
| INPUT-141 | Sign-in needed or missing folder: no option read; controls cleared. | components/chat/NewThread.tsx:195-204 | Check |
| INPUT-142 | Option read failure shows "Couldn't read options · Retry" with the error as tooltip. | components/chat/NewThread.tsx:432-442 | Check |
| INPUT-143 | A session is created just to read options only if it can be removed (non-ACP, or ACP with delete): "Options…" button; otherwise "More options after the first message". | components/chat/NewThread.tsx:73, 244-259, 443-455 | smoke:325-330, 379 |
| INPUT-144 | Remembered choices are preapplied; a remembered model triggers a second read for that model's thinking levels. | components/chat/NewThread.tsx:115-190 | smoke:477-480 |
| INPUT-145 | Remembered model unavailable: send blocked with "no longer lists the model…" or "The previous model is unavailable…", plus "Use default model". | components/chat/NewThread.tsx:235-242, 456-465 | Check |
| INPUT-146 | Changing model re-reads options; if the agent did not apply it, toast and reload; still-valid other choices are kept and the model's remembered thinking level applied. | components/chat/NewThread.tsx:261-334 | Check |
| INPUT-147 | Send blocked reasons, in order: sign in; folder not a known project (remote client); folder missing; options loading; model unavailable. | components/chat/NewThread.tsx:345-353 | Check each |
| INPUT-148 | Start sends only options the user's choice changes from the agent default, and remembers last agent and last real project. | components/chat/NewThread.tsx:406-416 | Check: inspect `threads.start` |
| INPUT-149 | Heading: project monogram and name (folder-x if missing), path line when two projects share a name, else "New thread"; hidden while the first message is outgoing, which then shows above the box. | components/chat/NewThread.tsx:369-395 | Check |
| INPUT-150 | Sign-in card with the agent's sign-in methods sits above the composer. | components/chat/NewThread.tsx:396, 628-643 | smoke:380 (absent when signed in) |
| INPUT-151 | Below 640px the content sits at the bottom, left aligned; header with sidebar button shows only on narrow screens or a collapsed sidebar, and is a window drag region. | components/chat/NewThread.tsx:362-374 | Check at 390px |

### 1.9 Project and worktree pickers

| ID | Behaviour | Source | How to verify |
|---|---|---|---|
| INPUT-152 | Offered projects exist, are not hidden, not scratch/temp and not quick-chat folders; sorted pinned, last activity, name, path. | components/chat/NewThread.tsx:75-86; components/chat/ProjectPicker.tsx:25-27 | Check |
| INPUT-153 | "Quick chat" is always first; then projects with monogram, name, `~` path, pin icon, tick on the selection. | components/chat/ProjectPicker.tsx:58-69, 196-214 | smoke:351-355 |
| INPUT-154 | Projects inactive beyond the sidebar activity setting go under "Older projects (n)"; pinned, selected and thread-less ones stay above; 0 days disables the split. | components/chat/ProjectPicker.tsx:86-112 | Check |
| INPUT-155 | Search: all terms over name, path, `~` path; quick chat matches its name, "quick", "scratch". First match highlighted only while searching. "No matching projects" when empty. | components/chat/ProjectPicker.tsx:71-84, 135, 180-182 | Check |
| INPUT-156 | Query resets on each open; popup opens upward, ≤24rem wide, ≤22rem tall, list scrolls without scrolling the page. | components/chat/ProjectPicker.tsx:123-129, 175-184 | Check |
| INPUT-157 | "Add folder…" opens the folder browser, adds and selects it (errors toast); disabled with an explanation for remote clients that cannot manage the host. | components/chat/ProjectPicker.tsx:225-241; components/chat/NewThread.tsx:336-343, 487 | Check |
| INPUT-158 | Trigger shows quick-chat icon or monogram, name, and the path from 640px up. | components/chat/ProjectPicker.tsx:146-173 | Check at both widths |
| INPUT-159 | Worktree picker appears with more than one existing worktree: branch, short head or folder name, "main"/"detached"/"worktree" markers, path; choosing retargets the draft. | components/chat/NewThread.tsx:100-113, 480-482, 577-626 | Check in a repo with worktrees |

### 1.10 Questions and approvals

| ID | Behaviour | Source | How to verify |
|---|---|---|---|
| INPUT-160 | Pending approvals and questions dock above the composer, outside the scroller, stacked, max 55% of viewport height with scroll. | components/chat/ThreadView.tsx:168-201 | smoke:418 |
| INPUT-161 | Question card title is the agent's own when title equals detail, else "{agent} has a question". | components/chat/QuestionCard.tsx:34-39 | Check |
| INPUT-162 | One question at a time with "n/total"; heading is the question's header, "Question n", or the card title. | components/chat/QuestionCard.tsx:189-193, 236-240 | Check |
| INPUT-163 | Header row collapses/expands the card; collapsed shows heading and question on one line. | components/chat/QuestionCard.tsx:210-240 | Check |
| INPUT-164 | X dismisses the request (answers `cancelled`); disabled while submitting. | components/chat/QuestionCard.tsx:124-131, 241-249 | Check |
| INPUT-165 | Request detail shows above the first question only, if it differs from heading and text (scrolls past 6rem). Question text renders as Markdown; body scrolls past min(22rem, 36% viewport). | components/chat/QuestionCard.tsx:197-199, 251-266 | Check with long detail |
| INPUT-166 | Single choice shows radios; multi-select shows checkboxes and toggles. A description equal to the label is omitted. | components/chat/QuestionCard.tsx:267-296, 364-392; components/chat/questionForm.ts:14-30 | questionForm.test.ts "keeps choices and custom text together…" |
| INPUT-167 | Picking a single choice on a non-last question advances after 200 ms; typing, navigating or submitting cancels the pending advance. | components/chat/QuestionCard.tsx:133-147, 165-166 | Check: pick then type within 200 ms |
| INPUT-168 | An optional single choice can be unticked by clicking it again. | components/chat/questionForm.ts:26-28 | questionForm.test.ts "lets optional single-select choices be deselected…" |
| INPUT-169 | Free text (if allowed) replaces a single choice and vice versa; with multi-select both count, duplicates removed. Choices show unselected while single-select custom text is active. | components/chat/questionForm.ts:32-63; components/chat/QuestionCard.tsx:196, 271 | questionForm.test.ts "replaces single-select choice with custom text…" |
| INPUT-170 | Whitespace-only text is no answer; free text is ignored when not allowed. | components/chat/questionForm.ts:36, 53 | questionForm.test.ts "treats whitespace-only…", "ignores free text…" |
| INPUT-171 | Next needs the current required question answered; Submit needs all required ones. Optional unanswered ones are left out. "Optional" is labelled. | components/chat/questionForm.ts:65-88; components/chat/QuestionCard.tsx:177-195, 332-354 | questionForm.test.ts "blocks submission until all required…", "allows submitting optional…" |
| INPUT-172 | "Previous" appears after the first question; "Submitting…" and disabled controls while sending; failure toasts and re-enables. | components/chat/QuestionCard.tsx:115-122, 338-352; state/store.ts:2247-2251 | Check with a failing respond |
| INPUT-173 | Enter in the free-text field performs Next/Submit (IME guarded). | components/chat/QuestionCard.tsx:313-317 | Check with IME |
| INPUT-174 | Keys 1–9 pick a choice only with focus inside the card, not in a text field or popup, without Ctrl/⌘/Alt, not composing, not collapsed; key repeat is swallowed. | components/chat/QuestionCard.tsx:22-32, 149-163; components/chat/questionShortcuts.ts:1 | questionShortcuts.test.ts (all three) |
| INPUT-175 | Number badges show only while the card has focus, hidden while its text field is focused and on narrow screens. | components/chat/QuestionCard.tsx:296-300 | Check |
| INPUT-176 | Moving between questions keeps focus in the card (text field for text-only questions). | components/chat/QuestionCard.tsx:93-113 | Check: answer a 3-question card by keyboard only |
| INPUT-177 | Answers and page index survive switching threads and reload, for the 20 most recent cards, per host. | components/chat/questionProgress.ts:16-58; components/chat/QuestionCard.tsx:54-75 | questionProgress.test.ts "survives a reload…", "keeps only the latest cards" |
| INPUT-178 | Stored answers are reused only if question ids and texts match; they are deleted once the request resolves. | components/chat/questionProgress.ts:20, 43-62; state/store.ts:612 | questionProgress.test.ts "does not fill a different question…" |
| INPUT-179 | Approval card: "Waiting for you", title, detail in a monospace block (scrolls past 10rem), one button per option in the agent's order, first `allow_once` highlighted. | components/chat/Items.tsx:575-625 | smoke:418, 835 |
| INPUT-180 | Approval digits 1–9 work when focus is within the option buttons; repeat, composition and modifiers are ignored; badges appear only on focus (hidden on narrow screens). | components/chat/Items.tsx:598-622 | smoke:419-429 |
| INPUT-181 | Auto-deny countdown "Auto-denies in m:ss", ticking each second, rounding up, stopping at 0. | components/chat/Items.tsx:526-545, 584-588 | format.test.ts "formats countdowns"; smoke:1226-1248 |
| INPUT-182 | Per-thread "Auto-deny tool requests after 2 min" checkbox in thread menus, only if the agent supports it and the thread is live or resumable and not archived. | components/ThreadMenuActions.tsx:69-83 | smoke:1220-1248 |
| INPUT-183 | Resolved requests collapse to one row with "You chose: X", "Answered: …", "Cancelled" or "Auto-denied"; rejections in error colour. | components/chat/Items.tsx:513-570 | Check each resolution |

### 1.11 History edit, fork, rewind, side questions

| ID | Behaviour | Source | How to verify |
|---|---|---|---|
| INPUT-184 | With rollback: "Edit from here" on each turn-opening message only (not mid-turn steers, not a turn whose start may be on an unloaded page). | components/chat/historyEdit.ts:17-52 | historyEdit.test.ts "keeps only the first user message…", "uses rollback when supported…" |
| INPUT-185 | Without rollback but with per-turn fork: first message "Edit in new chat", later ones "Edit in new branch" from the previous turn end; none after cancelled, failed or synthetic (`acp:`, `replay:`) turns. Unloaded history never counts as turn 1. | components/chat/historyEdit.ts:9-13, 54-97 | historyEdit.test.ts other cases |
| INPUT-186 | Edit asks for confirmation; the dialog cannot be closed while busy and ignores double confirm. | components/chat/Timeline.tsx:685-706, 761-790 | Check |
| INPUT-187 | Rollback puts the message into the box above the existing draft, then removes turns; if background work exists the dialog turns into destructive "Release and edit". | components/chat/Timeline.tsx:693-706, 776-783; state/store.ts:2337-2356 | smoke:548-564 |
| INPUT-188 | A rejected or cancelled rollback restores the previous draft (if untouched since), its receipt and warning. | state/store.ts:2357-2367 | smoke:553-557 |
| INPUT-189 | Branch edit forks, fills the new thread's box, opens and focuses it. New-chat edit fills that project's new-thread draft and navigates there. | components/chat/Timeline.tsx:708-739; state/store.ts:2178-2193 | Check both |
| INPUT-190 | If images cannot be restored: "Some images could not be restored. Add them again." | components/chat/Timeline.tsx:701, 715, 736 | Check |
| INPUT-191 | Turn footer offers "Fork from here" (native turn id) or "Fork" on the last turn (whole-thread fork); thread menu "Fork" is disabled unless idle. | components/chat/Timeline.tsx:566-572; components/chat/ThreadView.tsx:520-524 | Check |
| INPUT-192 | Rewind files: preview (checking spinner, file list, +/−) where supported, else direct confirm; shows unavailable/error states, a skipped-links result, or "Files rewound" toast. | components/chat/Timeline.tsx:798-920; state/store.ts:2420-2427 | Check with a checkpoint-capable fake |
| INPUT-193 | Side panel input: autofocus on fine pointer, Enter asks (Shift+Enter newline, IME guarded, never on touch), grows to 10rem, disabled if unsupported. | components/drawer/SidePanel.tsx:30-35, 94-116 | smoke:598-601 |
| INPUT-194 | One side question pending at a time; spinner or inline error per question; Clear disabled while pending; list sticks to the bottom. | components/drawer/SidePanel.tsx:28, 37-47, 53-92 | Check |
| INPUT-195 | Side answers stay out of the conversation; the unsent side text is kept per thread in memory only; agents without side history get a note. | state/store.ts:2374-2418; components/drawer/SidePanel.tsx:89-91 | smoke:596-605 |
| INPUT-196 | "Ask" on a selection appends the quote to the side box, opens the panel and focuses it. | state/store.ts:2380-2384; components/chat/SelectionActions.tsx:244-256 | Check |

### 1.12 Voice: button and flow

| ID | Behaviour | Source | How to verify |
|---|---|---|---|
| INPUT-197 | Button shown only for a writable composer in a secure context; hidden when not set up on a remote device or unsupported platform. | components/chat/Composer.tsx:1001-1003; components/chat/VoiceButton.tsx:413-415 | Check |
| INPUT-198 | Not set up: popover with model name, download size, Download (local only) and Settings, plus OS dictation tip (Fn Fn / Win+H). Status refreshes on open. | components/chat/VoiceButton.tsx:488-553 | Check without a model |
| INPUT-199 | Installing: spinner on the button, tooltip and bar with percent and stage (downloading, extracting, moving). Success closes the popover; failure toasts. | components/chat/VoiceButton.tsx:43-46, 409-412, 510-520; state/store.ts:2734-2749 | Check |
| INPUT-200 | Tap toggles recording. | components/chat/VoiceButton.tsx:344-370 | smoke:893-910 |
| INPUT-201 | Holding ≥300 ms is push-to-talk: release transcribes. | components/chat/VoiceButton.tsx:48, 362-370 | smoke:947-954 |
| INPUT-202 | Only the primary left pointer; pressing does not move focus; no context menu, text selection or touch scrolling on the button. | components/chat/VoiceButton.tsx:467-479 | Check |
| INPUT-203 | Keyboard activation of the focused button toggles. | components/chat/VoiceButton.tsx:472-476 | Check: Tab to mic, Space |
| INPUT-204 | Hold shortcut (Ctrl/⌘+Shift+M, remappable): key repeat and open overlays ignored, never types into the box, releasing any key of the combo ends the hold. | components/chat/VoiceButton.tsx:378-390; lib/keyboard.ts:82, 188 | smoke:929-941 |
| INPUT-205 | Releasing a hold before the mic is granted cancels, and a late grant is released at once. | components/chat/VoiceButton.tsx:298-302, 362-370 | smoke:964-982 |
| INPUT-206 | Window blur or pointer cancel ends a keyboard hold (even a short one) or a long pointer hold; a short pointer tap survives as toggle mode. | components/chat/VoiceButton.tsx:366-369, 391-396 | smoke:983-994 |
| INPUT-207 | While starting: spinner, label "Cancel"; a second press cancels only after 300 ms, so a double click does not undo itself. | components/chat/VoiceButton.tsx:354-358, 455 | smoke:1020-1030 |
| INPUT-208 | A new pointer press ends a recording whose release event was lost. | components/chat/VoiceButton.tsx:345-353 | smoke:996-1031 |
| INPUT-209 | Recording pill: red dot scaled by input level, m:ss timer, spinner while segments transcribe, "Stop & transcribe" and Cancel. The mic button is hidden but stays mounted. | components/chat/VoiceButton.tsx:417-452, 464 | smoke:907, 1005 |
| INPUT-210 | After stop: spinner with "Transcribing…" or "Polishing…" (text hidden below 640px). | components/chat/VoiceButton.tsx:446-451 | Check |
| INPUT-211 | Escape cancels starting or recording (nothing is submitted), or skips polishing and keeps the raw text. | components/chat/VoiceButton.tsx:331-342 | smoke:961-963 |
| INPUT-212 | Leaving the composer releases the mic, aborts requests and discards pending results. | components/chat/VoiceButton.tsx:99-108, 329 | smoke:895-899 |
| INPUT-213 | Segments are sent for transcription while still recording and typed into the box live, replacing the session's own text span as it grows. | components/chat/VoiceButton.tsx:185-230, 295-300 | Check: dictate >28 s |
| INPUT-214 | If the user edited that span meanwhile, only the new piece is appended at the caret; the edit is never overwritten. | components/chat/VoiceButton.tsx:204-213; components/chat/Composer.tsx:295-312 | Check |
| INPUT-215 | Insertion replaces the selection and adds a space only between Latin letters/digits/punctuation, never around CJK. | components/chat/Composer.tsx:313-327 | Check: unit test |
| INPUT-216 | Clips under 250 ms are dropped, except a trailing fragment after an earlier segment. | components/chat/VoiceButton.tsx:245-248, 296 | Check |
| INPUT-217 | Nothing recognised: distinct toasts for no audio delivered, only silence, or speech without words; suppressed after a transcription error. | components/chat/VoiceButton.tsx:256-258 | Check each |
| INPUT-218 | Flush timeout toasts "The last moment of the recording may be missing." | components/chat/VoiceButton.tsx:244 | Check by stalling the audio thread |
| INPUT-219 | Start errors: timeout → "The microphone sent no sound…", other errors show their message, else "Microphone access was denied." | components/chat/VoiceButton.tsx:312-323 | smoke:1033-1046 |
| INPUT-220 | Local recognition or local polishing warms up as recording begins. | components/chat/VoiceButton.tsx:284-289 | Check RPC log |
| INPUT-221 | With AI polishing on, the whole transcript is polished once; applied only if the span is untouched, with an "Original" undo action on the toast. | components/chat/VoiceButton.tsx:118-177, 252-255 | smoke:940-944 |
| INPUT-222 | Polishing gives up after 18 s or on a fallback reason: "…original transcript was kept." | components/chat/VoiceButton.tsx:128-162 | Check with a stalled endpoint |
| INPUT-223 | Context terms sent with voice requests: project folder name (not scratch folders or `.verre`) and agent name, each ≤48 chars without `/ \ , =` or newlines, deduplicated. No file or history content. | lib/audioRecorder.ts:477-497 | audioRecorder.test.ts "keeps visible project and agent names…" |

### 1.13 Voice: capture and audio processing

| ID | Behaviour | Source | How to verify |
|---|---|---|---|
| INPUT-224 | Mic requested mono with echo cancellation, noise suppression and auto gain. | lib/audioRecorder.ts:63-70 | Check device settings |
| INPUT-225 | Engine start has 6 s to succeed and is abortable; any failure stops tracks and closes the context. | lib/audioRecorder.ts:50, 72-93 | smoke:1011-1046 |
| INPUT-226 | Capture runs on the audio thread in 4096-sample blocks (ScriptProcessor fallback); stop flushes the partial block, waiting at most 3 s. | apps/web/public/recorder-worklet.js; lib/audioRecorder.ts:104-155 | Check: last word is present after stop under CPU load |
| INPUT-227 | Level meter = min(1, RMS × 4.5) per block. | lib/audioRecorder.ts:176 | Check |
| INPUT-228 | Speech detection: onset above max(0.015, floor×2.5), continue above max(0.01, floor×1.7), ends after 650 ms quiet; floor adapts (0.96/0.04) within 0.004–0.035. | lib/audioRecorder.ts:249-266 | Check: golden-file test of `Segmenter` |
| INPUT-229 | Keeps 4 blocks of pre-roll before speech and 4 of tail; longer pauses are trimmed to 1.1 s inside speech. | lib/audioRecorder.ts:2-7, 284-293 | Check |
| INPUT-230 | From 18 s, a natural pause of 850 ms ends a segment, no overlap. | lib/audioRecorder.ts:296-311 | audioRecorder.test.ts "keeps normal utterances whole…" |
| INPUT-231 | At 28 s it cuts at the last ≥1.2 s pause, else the longest pause (≥200 ms) in the last 10 s, else the quietest block with 600 ms overlap. | lib/audioRecorder.ts:313-335, 352-389 | audioRecorder.test.ts "carries boundary overlap when forced to cut…" |
| INPUT-232 | Segments without speech are dropped. If speech was never detected, the last ≤28 s (≥250 ms) is still sent on stop, so quiet mics work. | lib/audioRecorder.ts:268-277, 337-350 | Check with a very low gain mic |
| INPUT-233 | Stitching adds spaces between Latin text and between Latin and CJK; after a forced cut removes the duplicated overlap (≤28 chars; ASCII needs ≥3 and word boundaries) and doubled punctuation. | lib/audioRecorder.ts:402-475 | audioRecorder.test.ts "stitchTranscript" (three cases) |
| INPUT-234 | Resampled to 16 kHz with a Hann-windowed sinc low-pass (cutoff 0.45×16 kHz, 64-phase table for non-integer ratios). | lib/audioRecorder.ts:519-576 | audioRecorder.test.ts "preserves speech-band 1 kHz…" |
| INPUT-235 | Upload is 16 kHz mono 16-bit PCM WAV, base64. | lib/audioRecorder.ts:499-517, 578-615 | smoke:914-917 |

### 1.14 Thread state, quick chats and session management helpers

| ID | Behaviour | Source | How to verify |
|---|---|---|---|
| INPUT-236 | Busy = `running` or `awaiting_input`. | state/threadState.ts:7-12 | threadState.test.ts status matrix |
| INPUT-237 | Attention order: awaiting input, unseen failure, running, open unanswered question (unless archived). | state/threadState.ts:14-29 | threadState.test.ts "asks for an answer after the turn ended…", "forgets a failure…" |
| INPUT-238 | Status-change alerts only for input and unseen failure on root threads; completion alerts skip child, archived and excluded Codex cloud/remote threads. | state/threadState.ts:31-53 | Check: unit-test `transitionKind`, `completionCounts` |
| INPUT-239 | Quick-chat folder: empty path, known desktop-app scratch paths, home dir, configured quick-chat dirs; pinned, hidden or user-added folders stay projects. | lib/quickChats.ts:4-36 | quickChats.test.ts "lists %s under quick chats", "keeps %s a project" |
| INPUT-240 | Scratch/temp detection: `tmp.`/`scratch-`/`temp-` names, `.orchestra`, `.verre`, `temp`, `/tmp`, `/var/folders`. | lib/quickChats.ts:39-50 | Check: unit test |
| INPUT-241 | Session management capabilities default to none for an unlisted agent; native rename and delete follow them. | lib/sessionManagement.ts:3-8 | sessionManagement.test.ts "falls back to nothing…" |
| INPUT-242 | Resume command substitutes `{id}` and double-quotes (escaping `" \ $ \``) parts a shell would split; absent without command or id. | lib/sessionManagement.ts:11-19 | sessionManagement.test.ts "resumeCommand" (three cases) |

## 2. Performance and reliability optimizations already present

| ID | Optimization | Source | How to verify |
|---|---|---|---|
| INPUT-P01 | Mention targets cached 30 s per agent+cwd, concurrent requests share one promise, failures are evicted, expired entries swept. | components/chat/Composer.tsx:59-75 | Check RPC count while typing |
| INPUT-P02 | File search debounced 80 ms with a request counter that drops stale answers, plus local re-filtering. | components/chat/Composer.tsx:363-381, 424 | Check RPC count |
| INPUT-P03 | Images upload at attach time, so send usually waits for nothing; concurrent uploads of one image share a promise. | state/store.ts:1532, 2659-2671 | Check one POST per image |
| INPUT-P04 | An upload that finishes after its draft is gone is deleted from the core. | state/store.ts:2664-2666; components/chat/Composer.tsx:517 | Check storage after remove-while-uploading |
| INPUT-P05 | Attachments no draft or outgoing message holds are released (object URL and core file). | state/store.ts:1477-1489 | Check storage after send |
| INPUT-P06 | Restored previews load lazily, once per image, retried on reconnect. | state/store.ts:1533, 2686-2699; components/chat/Composer.tsx:246-249 | Check |
| INPUT-P07 | Size limits are checked before any bytes move. | components/chat/Composer.tsx:226-237 | Check no request for a 25 MiB image |
| INPUT-P08 | Messages carry attachment ids, so frames stay small; the core inlines the bytes. | api/attachments.ts:22-24 | Inspect the send frame |
| INPUT-P09 | Idempotent send receipts with `recoverOnly`, automatic retry across reconnects. | state/store.ts:1597-1654 | smoke:1331-1420 |
| INPUT-P10 | Desktop: the receipt is written to disk before the request leaves; writes are serialised. | state/store.ts:283-285, 1626 | Check: kill during send, restart, no duplicate |
| INPUT-P11 | Pending drafts and preferences are flushed before switching host (1.5 s cap). | state/store.ts:1236-1250 | Check |
| INPUT-P12 | Per-queue-entry in-flight map prevents double take-back. | state/store.ts:1685-1698 | stopQueue.test.ts |
| INPUT-P13 | Optimistic setting change with a stale-response guard. | state/store.ts:2253-2262 | Check |
| INPUT-P14 | New-thread option reads are sequence-numbered; stale answers are ignored. | components/chat/NewThread.tsx:56, 192-334 | Check |
| INPUT-P15 | Composer fit measures a hidden copy (no visible relayout loop) and only updates state when the result differs. | components/chat/composerFit.ts:79-126; components/chat/Composer.tsx:973-987 | Check no flicker while resizing |
| INPUT-P16 | Partitioning, suggestion list and voice context terms are memoised. | components/chat/Composer.tsx:290-293, 395, 598 | Profile typing in a long thread |
| INPUT-P17 | Per-draft store selectors keep streaming updates from re-rendering the composer's text. | components/chat/Composer.tsx:211, 217-218 | Profile typing during streaming |
| INPUT-P18 | Question card is memoised; stored progress is capped at 20. | components/chat/QuestionCard.tsx:41; components/chat/questionProgress.ts:17, 48-57 | questionProgress.test.ts |
| INPUT-P19 | Slow clocks only: limits 30 s, outgoing 1 s, countdown stops at zero. | components/chat/RateLimits.tsx:150; components/chat/OutgoingMessage.tsx:14; components/chat/Items.tsx:538-542 | Check idle CPU |
| INPUT-P20 | Voice capture off the UI thread so streaming replies cannot drop or repeat audio. | lib/audioRecorder.ts:108-110 | Dictate while a reply streams |
| INPUT-P21 | Long dictation is segmented and transcribed in the background through one serial queue, preserving order. | components/chat/VoiceButton.tsx:185-230 | Check order with a slow first segment |
| INPUT-P22 | A session counter and AbortController make late mic, transcribe and polish results no-ops. | components/chat/VoiceButton.tsx:99-108, 188-198, 274-275, 301-304 | smoke:895-899, 964-995 |
| INPUT-P23 | Start (6 s), flush (3 s) and polish (18 s) timeouts keep voice from hanging. | lib/audioRecorder.ts:50, 106; components/chat/VoiceButton.tsx:135 | smoke:1033-1038 |
| INPUT-P24 | Model warm-up during recording hides load time. | components/chat/VoiceButton.tsx:284-289 | Check latency |
| INPUT-P25 | Precomputed resampling kernels; base64 built in 32 KiB chunks. | lib/audioRecorder.ts:530-551, 608-615 | Time a 28 s clip |
| INPUT-P26 | Silent fallback buffer is capped at 28 s of audio; long silences are trimmed, bounding memory and upload size. | lib/audioRecorder.ts:268-274, 284-293 | Record 5 minutes of silence |

## 3. Provided for free by the browser

| ID | The browser provides | Relied on at | Native app needs |
|---|---|---|---|
| INPUT-B01 | IME: preedit text, candidate window at the caret, composition flag. | message box, side box, question field, search inputs | A text editor with full IME: preedit rendering, candidate-window rectangle, and Enter/Escape/arrows/digits suppressed while composing. Test Pinyin, Japanese, Korean. |
| INPUT-B02 | Spellcheck underlines and suggestions (textarea default; no attribute turns it off). | components/chat/Composer.tsx:818 | OS spellcheck integration (ISpellChecker, NSSpellChecker, hunspell) or an explicit decision to drop it. |
| INPUT-B03 | Undo/redo stack. | message box and inputs | Own undo stack. Decide whether autocomplete, quote and voice inserts are one undo step each; scripted value changes in a browser generally are not undoable, so native can do better. |
| INPUT-B04 | Caret movement by word/line, Home/End, selection by keyboard and mouse, double/triple click, drag-to-move text, caret kept in view. | message box | Editor widget with all of these, per-platform key maps. |
| INPUT-B05 | Cut/copy/paste, plain-text paste, right-click context menu. | message box and inputs | Clipboard access and a context menu. |
| INPUT-B06 | Clipboard images delivered as PNG files, including screenshots. | components/chat/Composer.tsx:852-869 | Read DIB/PNG (Windows), NSPasteboard images, X11/Wayland image types, file lists (CF_HDROP); encode to PNG. |
| INPUT-B07 | HTML drag events (web) and, in the shell, OS file drop with paths. | components/chat/Composer.tsx:721-740, 535-547 | OS drag-and-drop with enter/leave for highlight and file paths; files dragged from browsers or mail that have no path. |
| INPUT-B08 | File picker. | components/chat/Composer.tsx:989-999 | Native open dialog (multi-select). |
| INPUT-B09 | Image decoding, object URLs, cover-cropped thumbnails, EXIF orientation, GIF animation. | components/chat/Composer.tsx:795 | Decoders for PNG/JPEG/GIF/WebP, EXIF rotation, cached downscaled textures. |
| INPUT-B10 | Microphone capture with echo cancellation, noise suppression, auto gain. | lib/audioRecorder.ts:63-70 | Capture library plus voice processing (OS communications mode / VoiceProcessingIO, or an APM library). Raw capture changes recognition quality and the detector thresholds. |
| INPUT-B11 | Permission prompt and denial errors. | lib/audioRecorder.ts:63 | macOS usage description and TCC handling; Windows/Linux privacy-denied errors with a clear message. |
| INPUT-B12 | AudioWorklet thread and message port. | apps/web/public/recorder-worklet.js | Real-time capture callback with a lock-free buffer, rebuffered to 4096-sample blocks (pre-roll and tail are counted in blocks). |
| INPUT-B13 | A context sample rate of 44.1/48 kHz whatever the device does. | lib/audioRecorder.ts:165 | Accept any device rate and format, downmix, and upsample rates below 16 kHz (see quirk Q3). |
| INPUT-B14 | Auto-growing text area and scrollable overlays. | components/chat/Composer.tsx:330-339 | Text layout measurement for height, internal scrolling. |
| INPUT-B15 | Flex layout, ellipsis truncation, line clamp, break-anywhere wrapping, container queries, ResizeObserver, CJK/emoji shaping and font fallback. | composer row, pickers, queue rows, cards | A layout and text engine that offers these; composerFit's arithmetic ports, its measurements do not. |
| INPUT-B16 | Menus, popovers, combobox, dialogs, tooltips with focus trapping and return, outside-click and Escape dismissal, keyboard navigation and typeahead (Base UI on the DOM). | add menu, pickers, project combobox, edit dialogs | A popup system with all of these, including positioning above the trigger with viewport collision. |
| INPUT-B17 | Focus ring, Tab order, `focus-within` styling, event path containment. | number shortcuts and badges | A focus tree that can answer "is focus inside this card / a popup / a text field". |
| INPUT-B18 | Accessibility tree from roles and ARIA (listbox, option, alert, status, pressed, expanded, keyshortcuts). | throughout | AccessKit or equivalent; announce the alert and status banners. |
| INPUT-B19 | `localStorage`/`sessionStorage`, random ids, `fetch` with abort, WebSocket. | drafts, question progress, attachments | File-backed store with the same caps and per-host keys, OS RNG, HTTP client with cancel. |
| INPUT-B20 | Pointer type, visual viewport and on-screen keyboard, safe-area insets, iOS pointer quirks. | components/chat/Composer.tsx:873; components/Shell.tsx:179-200 | Needed only if the native UI also replaces the phone/remote web client. |
| INPUT-B21 | OS dictation and autocorrect work inside any text field. | components/chat/VoiceButton.tsx:549 ("Or use system dictation") | The custom editor must register as an OS text input client, or that tip becomes false. |

## 4. Hardest items to reproduce

1. **The text editor (B01–B05, B14, B21).** IME, undo, selection, spellcheck, dictation and accessibility all come with `<textarea>`. The composer also needs exact caret offsets for autocomplete, quote insertion and live replacement of a voice span. Offsets in the web code are UTF-16 units; a Rust port must pick one unit and convert consistently.
2. **The delivery state machine (INPUT-071 to 092, 101, 102, P09, P10).** Optimistic clearing, take-back, receipts, `recoverOnly`, `delivery_unknown`, queue restore and restart recovery interact. A mistake duplicates or loses a message. Port it as headless logic with tests for each smoke scenario before building widgets.
3. **Voice capture parity (224–235, B10–B13).** `Segmenter`, stitching and the resampler port directly. Device handling, voice processing and permissions do not, and they change what the thresholds see.
4. **Clipboard images and drag-and-drop (048–067, B06, B07, B09).** Formats differ per OS, and paths behave differently on this host and another one.
5. **Popups and focus scoping (107–129, 152–159, 174–180, B15–B17).** Number shortcuts, Escape and hold-to-talk depend on knowing what has focus and which overlay is open. The global rules are implicit DOM queries (`overlayOpen`, `closest('[role=…]')`) that need an explicit native model.
6. **Adaptive composer row (108–114).** The algorithm is tested and pure; it needs cheap off-screen text measurement in the native toolkit.

## 5. Quirks found while reading (decide before porting; none were reproduced)

| ID | Observation | Source |
|---|---|---|
| Q1 | The searchable option list handles Enter without an IME guard, so committing a candidate also picks a model. | components/chat/OptionPicker.tsx:236-249 |
| Q2 | Escape while dictating with focus in the box of a running thread would both stop the turn (global listener, registered first) and cancel the recording. | components/Shell.tsx:249; components/chat/VoiceButton.tsx:331-342 |
| Q3 | `downsample` returns input unchanged below 16 kHz, but the WAV header still says 16 kHz. Harmless with browser rates, wrong for an 8 kHz native headset. | lib/audioRecorder.ts:499-511, 519-520 |
| Q4 | Comments describe 7.5 s and 20 s segment limits; the constants are 18 s and 28 s. Port the constants. | lib/audioRecorder.ts:6, 9, 224-226, 296 |
| Q5 | Failed `fs.find` and `agents.mentions` reads show as "no matches", against product rule 9. | components/chat/Composer.tsx:69-72, 373 |
| Q6 | The composer's drop handler cancels every drop, so dragged plain text is probably not inserted in the web UI. | components/chat/Composer.tsx:735-739 |
| Q7 | A read-only composer still accepts web file drops (desktop drops are ignored). | components/chat/Composer.tsx:536, 735-739 |

Open question for the port's scope: several rows exist only for touch and remote phones (010, 151, B20). Keep them if the web client stays for remote access; drop them from the native checklist if it does.

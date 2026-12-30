# Native app parity checklist

Audit of `docs/native/inventory/{chat-rendering,input,shell,state}.md` against `apps/native` and
`crates/verre-client`. Only IDs that were missing or partial at the audit are listed; an ID not
listed behaved as the web does, as far as reading the code can tell.

- `[x]` closed since the audit.
- `[ ]` still missing or partial; the note says what is left and why.
- "not applicable" is behaviour of a browser or paired device, which the native window never is.

The math, diagrams and charts, voice, remote hosts and updater tasks have landed; their items
were re-checked against the code, not against a live second core, a microphone or a release.

## Chat rendering

- [x] RENDER-003 done: failure message with Retry and Back to list.
- [x] RENDER-004 done: Back to list.
- [x] RENDER-005 done: reconnecting and two retries.
- [x] RENDER-006 done: sign-in card in the thread view, also after a refused send.
- [x] RENDER-007 done: bare header with spinner and sidebar button.
- [x] RENDER-010 done differently: the child drawer docks its pending requests under the timeline instead of inline in it (not exercised: needs a delegating agent).
- [x] RENDER-014 done: agent and model, branch with worktree badge, main repository, folder and source.
- [x] RENDER-015 done: `verre_client::format::source_label`, unit-tested.
- [x] RENDER-018 done: double-click renames inline (all selected); Enter or blur commits, Escape cancels. The menu's Rename still opens the dialog.
- [x] RENDER-020 done: pills look pressed while their drawer is open.
- [x] RENDER-021 done: a second click also closes the list opened from a child peek.
- [x] RENDER-022 done: tooltip has the count and shortcut.
- [x] RENDER-024 done: raw log shows its shortcut; continuing in a terminal was already there.
- [x] RENDER-025 done: source and folder footer under the header menu.
- [x] RENDER-046 done: an in-progress call at or before the last turn end of an unobserved thread shows no spinner or shine.
- [x] RENDER-051 done: the outgoing message shows its pictures above the text (not exercised on screen: needs a pasted image).
- [x] RENDER-052 done: see INPUT-074.
- [x] RENDER-054 done: any upward scroll releases; scrolling down to within 48px of the end follows again, and the jump button hides inside that band.
- [x] RENDER-059 done: PageUp/Down, Home, End, arrows, Space/Shift+Space, Ctrl+Home/End and Meta+arrows (`timeline_scroll::step`).
- [x] RENDER-060 done: keys go to the timeline holding the focus, else (nothing focused) to the last pressed or wheeled one.
- [x] RENDER-061 done differently: GPUI never scrolls the list to a focused control, so tabbing cannot move or fight the reading position and follow is left alone.
- [x] RENDER-063 done: middle click starts autoscroll (speed by distance from a marker), ended by any press or Escape; the web gets this from the browser.
- [x] RENDER-069 done: follow flag, top item and offset kept in memory per thread.
- [x] RENDER-070 done: up to 3 older pages are read for the remembered item, then the remembered row is used.
- [x] RENDER-073 done: button above the first row with its loading state.
- [x] RENDER-075 done: a failed or empty page stops auto-loading; the button retries.
- [x] RENDER-078 done: short latest pages are filled (3 pages at most) without leaving follow; rows above the view are estimated, as the list does not measure them.
- [x] RENDER-102 done: folded groups open on a match; long user text is judged by its drawn height and expands.
- [x] RENDER-098 done: a failed find says so (771cb15).
- [x] RENDER-118 done: taller than 188px: clipped to 176px with a 28px fade and Show full message / Show less.
- [x] RENDER-119 done: message images open the lightbox.
- [x] RENDER-121 done: rewind and edit actions on user messages.
- [x] RENDER-124 done: blinking caret painted after the last rendered text of the streaming answer.
- [x] RENDER-127 done: 24rem box follows the stream until scrolled up past 24px; reopening follows again.
- [x] RENDER-128 done: time on hover.
- [x] RENDER-130 done: expandable rows are tab stops with a focus ring; Enter and Space toggle.
- [x] RENDER-133 done: file names in the title (already) and the full title as tooltip.
- [x] RENDER-138 done: see STATE-083.
- [x] RENDER-139 done: tool images open the lightbox.
- [x] RENDER-142 done: nested steps follow the newest until scrolled up past 24px.
- [x] RENDER-143 done: the open child's capsule is highlighted.
- [x] RENDER-144 done: a failed call's mark says "command failed · exit N".
- [x] RENDER-149 done: see INPUT-180.
- [x] RENDER-153 done: copy-only footer under the last answer of a turn without `turn_end` (not exercised on screen: the fake's replay records turn ends).
- [x] RENDER-156 done: model and effort by their option labels, only when changed, then duration or tokens.
- [x] RENDER-157 done differently: pointing shows the details as a tooltip; a click, Enter or Space opens the card.
- [x] RENDER-160 done: fork and history actions use one capability check, including a disabled agent.
- [x] RENDER-161 done: same check.
- [x] RENDER-162 done: edit from here (rollback), edit in new branch, edit in new chat.
- [x] RENDER-163 done: confirmation dialog; only rollback was exercised on screen (the fakes cannot branch).
- [x] RENDER-164 done: draft restored and focused, or the branch opens.
- [x] RENDER-165 done: rewind dialog with preview.
- [x] RENDER-166 done: refusal, skipped files and success toast.
- [x] RENDER-167 done: single newlines break lines.
- [x] RENDER-168 done: web heading sizes.
- [x] RENDER-174 done: raw HTML shows as text, except `<br>`, `<sub>`, `<sup>` and `<kbd>` (both clients since the audit). The native app lets them through only where a block has no other HTML.
- [x] RENDER-175 done: images from the web are named, never fetched. A picture beside a previewed document is shown (both clients since the audit).
- [ ] RENDER-179 partial: citations read `[n]` with their sources as a tooltip; the kit draws superscript only for HTML `<sup>` (raw HTML stays off) and footnotes, which would add a list under the message.
- [x] RENDER-181 done: URL tooltip.
- [x] RENDER-182 done: web link context menu.
- [x] RENDER-183 done: bare URLs stop before CJK prose.
- [x] RENDER-184 done: web trimming rules.
- [x] RENDER-185 done: inline code file links.
- [x] RENDER-186 done: line suffixes.
- [x] RENDER-187 done: `file://` and local path links.
- [x] RENDER-188 done: ref tags.
- [x] RENDER-189 done: click to preview, editor or reveal.
- [x] RENDER-190 done: network paths are copied.
- [x] RENDER-191 done: file link context menu.
- [x] RENDER-193 done differently: a hovered link takes its own shade and shows its tooltip; the kit underlines every link and fills no background behind one.
- [ ] RENDER-196 partial: the wrap toggle applies to every block of its message; the kit styles code blocks per text view.
- [x] RENDER-197 done: Markdown code, the source preview (a fenced block) and diffs follow the setting.
- [ ] RENDER-198 partial: syntect (two-face grammars) in Markdown also colours languages outside the list and has no 60k limit, as the kit highlights inside its Markdown view with no per-block switch; diffs and JSON follow the web's list and limit.
- [x] RENDER-201 done: rows divided by hairlines with no frame or header fill (the web's look), GFM alignment, top-aligned cells, horizontal scroll when too wide. The first column's padding hangs into the margin, as the kit pads every cell alike.
- [ ] RENDER-202 partial: columns keep a readable floor (the kit's, at least 160px or the content) so CJK never collapses; inline code in a long cell can still wrap, as the kit has no per-run wrapping rule.
- [x] RENDER-203 done: Markdown, CSV and rich table menu under each table, check for 1.2s.
- [x] RENDER-204 done: serializers in `verre_client::markdown::Table`, unit-tested.
- [x] RENDER-205 done: Windows writes CF_HTML plus Markdown text; elsewhere the HTML source goes as text (the web's fallback). The Windows write was not exercised, to leave the clipboard alone.
- [x] RENDER-206 done differently: inline `$$…$$` and `\[…\]` inside a paragraph are set in display style within the line, not on a line of their own.
- [x] RENDER-207 done: the web's `$` rules in `verre_client::math`, unit-tested; every other `$` is escaped before parsing.
- [x] RENDER-208 done: the parser's math constructs keep `_` and `*` literal.
- [x] RENDER-209 done: a closed `math` fence is display math.
- [x] RENDER-210 done differently: RaTeX with embedded KaTeX fonts; a display error also shows the parser's message under the source.
- [x] RENDER-211 done: wide display math scrolls in its own box.
- [x] RENDER-212 done: a selection copies the source as typed, drawn math is tinted, right-click offers Copy LaTeX.
- [x] RENDER-213 done: closed `mermaid` fences of finished messages, laid out off the UI thread by merman.
- [ ] RENDER-214 partial: the source view is not syntax highlighted; two-face has no Mermaid grammar.
- [x] RENDER-215 done: merman's message above the source.
- [x] RENDER-216 done: links, pictures, scripts and outside references are removed from the SVG (`apps/native/src/rich.rs`, unit-tested).
- [x] RENDER-217 done differently: theme colours and scaling match; layout and shapes are Mermaid's, not pele's.
- [x] RENDER-218 done: the lightbox gets a standalone `diagram.svg`; copying it gives a PNG.
- [x] RENDER-219 done: `visualize` marker lines of agent messages.
- [x] RENDER-220 done: `verre_client::chart::relative_html`, unit-tested.
- [x] RENDER-221 done differently: read when the row is first drawn (the list's overdraw stands for the 300px); Retry not exercised.
- [x] RENDER-222 done.
- [x] RENDER-223 done: a text scan finds the blocks, nothing in the file runs; unit-tested.
- [x] RENDER-224 done: unit-tested.
- [x] RENDER-225 done differently: number formats cover the common locales by a small table, not ICU.
- [x] RENDER-226 done.
- [x] RENDER-227 done.
- [x] RENDER-228 done: pointer and keys, with slider role, range and value text.
- [x] RENDER-229 done: `$ command`, "exit N", 18rem output box and a pulsing cursor while running (not exercised on screen: ACP has no terminal blocks).
- [x] RENDER-230 done: path relative to the folder with the full one as tooltip, open button on hover, "new file", +N −M; the changes drawer draws the bare form.
- [x] RENDER-231 done: +/− gutter, backgrounds, per-line syntax colours by extension, wrap setting, 24rem scroll. Past 1000 lines a copy button gives the whole text.
- [x] RENDER-234 done: uppercase label, highlighted pretty JSON, plain strings, 16rem.
- [x] RENDER-235 done: tool text is plain monospace.
- [x] RENDER-236 done: opens the editor, or copies the path without a folder or on a remote client.
- [x] RENDER-237 done: lightbox layer over the whole window, with backdrop and toolbar.
- [x] RENDER-238 done: fit/actual-size toggle.
- [x] RENDER-239 done: copy image to the clipboard (an SVG as PNG, not exercised) (not screenshotted; code path mirrors export::copy_markdown).
- [x] RENDER-240 done: download, via the OS save dialog (not exercised by the driver: the dialog blocks headlessly).
- [x] RENDER-241 done: nothing to release; the view closes on Escape, backdrop click or the close button.
- [x] RENDER-245 done: running labels shine (2.2s, 30 steps); off when Windows animations are off; macOS and Linux do not read that setting.
- [x] RENDER-P25 done: diff lines and counts are computed once per diff text.
- [x] RENDER-B01 done: the app owns one selection over the loaded thread (see porting-notes.md, Conversation selection). Touch handles are not built.
- [x] RENDER-B02 done: plain text laid out as the browser does; HTML too on Windows. Elsewhere the copy is plain text only.
- [x] RENDER-B03 done: right click on selected text offers Copy; link and file menus take over on those.
- [ ] RENDER-B23 partial: messages are readable, without table, list or heading structure (see Accessibility).

Added to both clients after the audit, sharing `verre_client` (`outline`, `terminal`, `tables`,
`chart`, `math`) and `verre_proto` (`diff`, `excerpt`): alert blocks, footnotes, links to headings,
front matter, relative links and pictures in previewed documents, terminal colours and overwritten
progress lines, numbered formulas, dragging an enlarged picture. Left different in the native app:
an alert inside another quote or list stays a plain quote, several numbers in one multi-line formula
keep their old place, and terminal output that moves the cursor up is shown line after line.

## Input

- [x] INPUT-002 done: grows to 40% of the window.
- [x] INPUT-006 done: Enter is left to the input method while composing.
- [x] INPUT-007 done: Alt+Enter adds a line.
- [x] INPUT-017 done: caret and selection stay while the box is unfocused; like the web they reset when the thread changes.
- [x] INPUT-024 done: caret moves reopen or close the menu.
- [x] INPUT-028 done: skills, plugins and apps (unit-tested; no fake agent offers them).
- [x] INPUT-029 done: ranking ported with a test.
- [x] INPUT-032 done: one heading per kind.
- [x] INPUT-033 done: the highlighted row scrolls into view.
- [x] INPUT-040 done: the box takes focus.
- [x] INPUT-048 done: BMP pastes become PNG (3444066).
- [x] INPUT-050 done: the Add menu says the agent takes no images.
- [x] INPUT-052 done: see 048 (3444066).
- [x] INPUT-055 done: files dropped anywhere go to the box on screen (not exercised: the driver cannot drag).
- [x] INPUT-061 done: a late pick writes to the draft it started from.
- [x] INPUT-063 done: thumbnails (user message, tool, composer attachment, drawer preview) open the lightbox.
- [x] INPUT-074 done: the hint appears after 10 s of starting (also RENDER-052).
- [x] INPUT-082 done: see RENDER-006.
- [x] INPUT-095 done: draft warnings can be closed.
- [x] INPUT-106 done: drafts are written when the window loses focus and on quit.
- [x] INPUT-107 done: focus returns to the box.
- [x] INPUT-109 done: settings turn into icons from the last backwards.
- [x] INPUT-110 done: safe settings move into More options.
- [x] INPUT-111 done: model label truncates, then becomes an icon, then the row wraps.
- [x] INPUT-112 done: the row is measured on every layout.
- [x] INPUT-113 done: More options has one picker per row.
- [x] INPUT-115 done: ring chip.
- [x] INPUT-116 done: row under the box; on the new thread page the chips share the project row.
- [x] INPUT-118 done: changed safe modes are emphasised.
- [x] INPUT-122 done: descriptions and two-line labels; the tooltip is by length (over 48 characters), as clipping cannot be asked.
- [x] INPUT-123 done: reset row.
- [x] INPUT-124 done: lists open centred on the current choice.
- [x] INPUT-125 done: searchable list above 12 choices.
- [x] INPUT-126 done: arrows wrap, Enter picks, typing returns to the top.
- [x] INPUT-130 done: source rules.
- [x] INPUT-131 done: limit chip.
- [x] INPUT-132 done: short labels.
- [x] INPUT-133 done: used or left, warning tones.
- [x] INPUT-134 done: tooltip.
- [x] INPUT-135 done: reset and age wording, ticking every 30 s.
- [x] INPUT-136 done: sidebar gauge popup.
- [x] INPUT-139 done: spinner and disabled refresh while agents load.
- [x] INPUT-143 done: Options button, or the after-first-message note.
- [x] INPUT-148 done: last agent and project are remembered (771cb15).
- [x] INPUT-149 done.
- [x] INPUT-150 done: sign-in card on the new thread page.
- [x] INPUT-153 done: pin mark.
- [x] INPUT-154 done: Older projects split (unit-tested).
- [x] INPUT-155 done: search (unit-tested).
- [x] INPUT-156 done: popup opens upward.
- [x] INPUT-157 done: folder browser.
- [x] INPUT-158 done: monogram, name and path from 640px.
- [x] INPUT-159 done: rows show the path.
- [x] INPUT-165 done: question text is Markdown; detail and body scroll.
- [x] INPUT-172 done: a refused answer re-enables the card and toasts.
- [x] INPUT-174 done: digits choose with focus in the card.
- [x] INPUT-175 done: badges while the card has focus.
- [x] INPUT-176 done: focus follows to the next question.
- [x] INPUT-180 done: approval digits and badges.
- [x] INPUT-184 done: rollback edit.
- [x] INPUT-185 done: branch and new-chat edit (not exercised on screen).
- [x] INPUT-186 done: confirmation dialog.
- [x] INPUT-187 done: rollback, with "Release and edit" after a background-work refusal (not exercised on screen).
- [x] INPUT-188 done: the store restores the draft.
- [x] INPUT-189 done: branch and new-chat flows (not exercised on screen).
- [x] INPUT-190 done: notice when images cannot be restored.
- [x] INPUT-191 done: see RENDER-160.
- [x] INPUT-192 done: rewind files.
- [x] INPUT-197 done.
- [x] INPUT-P01 done: targets cached 30 s per agent and folder.
- [x] INPUT-P15 done: probe buttons are laid out off screen; state changes only when the result differs.
- [ ] INPUT-B02 skipped: GPUI's text input has no spell checker; one would mean shipping dictionaries, against the light-runtime rule.

## Shell

- [x] SHELL-002 not applicable: the window signs in as the machine's own user with its first frame; the pairing page is the web UI's, for browsers. A core that cannot start shows the startup error window.
- [x] SHELL-012 done: refused host screen.
- [x] SHELL-018 done: see RENDER-003 to 006.
- [x] SHELL-019 done: a shell-level lightbox layer (apps/native/src/ui/lightbox.rs), deferred above the popup.
- [x] SHELL-020 done.
- [x] SHELL-024 done: narrow windows (under 768 design pixels) slide the sidebar over the page; backdrop, Escape and navigation close it.
- [x] SHELL-028 done: side buttons are ignored under dialogs, menus, the palette, pictures and the drawer.
- [x] SHELL-034 done: macOS leaves out the mark and name (not run on a Mac).
- [x] SHELL-035 done: New thread is highlighted on the new thread page.
- [x] SHELL-037 done.
- [x] SHELL-038 done: opens Settings, About (seen with a stubbed version).
- [x] SHELL-061 done: the filter popup stays open, shows the hidden count and two columns of sources.
- [x] SHELL-062 done: the filter button is tinted with Verre scope too.
- [x] SHELL-068 done: the status word shows on rows of 20rem or more without a context label.
- [x] SHELL-073 done: Mark as viewed, Open folder and Continue in terminal, in the web order (fork, parent and export stay).
- [x] SHELL-075 done: releases first, copies, opens the terminal (not run against a real agent).
- [x] SHELL-077 done: disabled with the reason.
- [x] SHELL-084 done: toasts offer Undo and Retry; the dialog closes at once.
- [x] SHELL-085 done: a kept folder asks to hide it.
- [x] SHELL-087 done: Loading until the preview arrives, Retry on failure.
- [x] SHELL-099 not applicable: web push is for paired browsers.
- [x] SHELL-114 done: the right drawer overlays a narrow window.
- [x] SHELL-117 done: file links open the preview drawer.
- [x] SHELL-119 done: launch outcome.
- [x] SHELL-120 done: same order as the web.
- [x] SHELL-122 done: expand and collapse all, and a spinner on refresh.
- [x] SHELL-126 done: full path tooltip.
- [x] SHELL-127 done: open in editor on each row.
- [x] SHELL-129 done: reveal added. The web folds the buttons below 16rem, which the drawer (at least 340px) never reaches.
- [x] SHELL-132 done: a read-only editor with line numbers, highlighting, the wrap setting and the linked line marked near the middle.
- [x] SHELL-134 done differently: native rasterises SVG as a picture via GPUI's own renderer rather than interpreting it as DOM/HTML, so there is nothing to sanitise the way DOMPurify guards the web's blob-URL `<img>`.
- [x] SHELL-135 done: preview images (raster and SVG) open the lightbox.
- [ ] SHELL-136 partial: skipped: GPUI draws no PDF, and a renderer would be a heavy dependency; the open-externally card is the web's own fallback.
- [x] SHELL-142 done: copy button per row, text selectable.
- [x] SHELL-143 done: the note is shown.
- [x] SHELL-144 to SHELL-150 done: switcher, host tag, refused screen, flushing before a switch, watching the other machines and diagnosing an unanswering one.
- [x] SHELL-151 not applicable: the native window is never a paired device.
- [x] SHELL-152 to SHELL-155 done: see STATE-181.
- [x] SHELL-156 done: folder browser dialog.
- [x] SHELL-157 done: a typed path is opened before it is chosen.
- [x] SHELL-158 done: System... opens the OS dialog (it starts where the OS chooses: GPUI takes no start folder).
- [x] SHELL-169 done: tooltips.
- [x] SHELL-B01 done: timeline rows are tab stops (RENDER-130).
- [x] SHELL-B02 done: sidebar rows, popup rows and request choices are tab stops; Tab leaves the message box.
- [ ] SHELL-B03 partial: controls are named (see Accessibility); what is left is listed there.

## State and protocol

Transport, auth and list loading run in-process or are ported in `verre-client`.

- [x] STATE-027 done, through STATE-034.
- [x] STATE-058 done: the view shows why the open failed.
- [x] STATE-062 done: two retries after a disconnected open.
- [x] STATE-083 done: the error stays in the row with Retry (also ends the endless re-read of RENDER-138).
- [x] STATE-138 done: Mark as viewed.
- [x] STATE-150 done, through STATE-159.
- [x] STATE-170 done: see SHELL-087.
- [x] STATE-172 done: see SHELL-075.
- [x] STATE-178 done.
- [x] STATE-181 done, through STATE-183.

## Accessibility

Checked on Windows by walking the UI Automation tree and Tab order of the running app (sidebar,
thread with a permission request, composer, new thread, settings, a confirmation dialog, palette).
It was not tried with Narrator or NVDA, so what is announced, and when, is unverified. The drawer,
lightbox, find bar, voice and remote pairing screens were not walked. macOS and Linux were not
checked.

GPUI gives a node only to elements with a role, and none to a plain `.child("text")`. A new
clickable `div` needs `.role`, `.aria_label` and `.tab_index(0)`; a disclosure uses
`widgets::disclosure`; a popup trigger needs `widgets::invocable` to be invocable; a
`PopupMenuItem::element` needs `.accessibility_label`.

Exposed: sidebar projects, groups and threads; user messages, agent replies, code and links;
thought and tool rows with their expanded state; permission and question cards (also a polite live
region); palette results, pickers and folder choices; settings sections, rows with their hint,
switches, segments and fields; confirmation dialog text.

Still missing:

- Plain text the app does not name: headings, the header breadcrumb, times and counts in the
  sidebar, badges and errors on agent cards, storage figures, empty states, notices and footers.
- A reply that streams in, or finishes, is not announced.
- Tables, lists and headings inside a message are read as plain text.
- Popup menus (component library): items have no Invoke pattern, the highlighted item is not
  reported while arrowing, and label rows have no name. Enter still chooses.
- Palette and pickers: focus stays on the input or list, and GPUI reports an active descendant only
  under the focused element, so arrowing is not announced. The selection is exposed.
- Dialogs without a visible title (palette) have no name; the dialog close button is named
  "Close" in every language (component library).
- Minimize, maximize and close are named but not invocable, because Windows hit-tests them. The
  window's own UI Automation Window pattern and Alt+Space work.

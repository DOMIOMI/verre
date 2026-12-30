# Client state and protocol handling inventory

Source for a behaviour-identical Rust reimplementation. Taken from the worktree at `9633b22` by reading the code. No build or test was run, so test names show what a test declares, not that it passes now.

## Conventions

| Alias | File |
|---|---|
| `store` | `apps/web/src/state/store.ts` |
| `tstate` | `apps/web/src/state/threadState.ts` |
| `dstore` | `apps/web/src/state/draftStorage.ts` |
| `shosts` | `apps/web/src/state/hosts.ts` |
| `updates`, `corePrefs`, `prefs`, `toast` | `apps/web/src/state/<name>.ts` |
| `ws`, `HT`, `session`, `client`, `protocol`, `attach`, `ahosts` | `apps/web/src/api/` `ws.ts`, `HostTransport.ts`, `session.ts`, `client.ts`, `protocol.ts`, `attachments.ts`, `hosts.ts` |
| `notif`, `qprog` | `apps/web/src/lib/notifications.ts`, `apps/web/src/components/chat/questionProgress.ts` |
| `comp/…` | `apps/web/src/components/…` |
| `server`, `rpc`, `sessions`, `service`, `storage`, `presence`, `push` | `crates/verre-core/src/` `server.rs`, `server/rpc.rs`, `sessions.rs`, `service.rs`, `storage.rs`, `presence.rs`, `push.rs` |

Test column: `file › name`. Web test files are unique by name. `websocket.rs` is `crates/verre-core/tests/websocket.rs`, one long custom-harness scenario. "none" means no test found that asserts the rule.

## 1. Rules

### 1.1 Connection and transport (`WsTransport`)

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-001 | Status is `connecting`, `open` or `closed`. Listeners get `(status, {info, reconnected})`; `info` (AppInfo) is present only on a hello-driven `open`. | ws:149-152; protocol:196-201 | ws.test.ts › notifies open status before flushing queued requests and sets closed before rejecting in-flight calls |
| STATE-002 | `app.hello` is the first frame on every socket: `clientName: "verre-web"`, `protocolVersion: 1`, `session` if one exists (read again per connect), `compression: ["gzip"]` if the client can decompress. `open` is reported only after its result. A rejected hello disconnects. | ws:236-267; client:22-29 | ws.test.ts › negotiates gzip compression and preserves frame order across compressed and plain frames |
| STATE-003 | Request ids are one increasing counter per transport, shared by hello and heartbeat. Missing params are sent as `{}`. Responses match by id and may arrive out of order; an unknown id is ignored; a missing `result` resolves to `{}`; `error` becomes a failure carrying `code` and `message`. | ws:106-107, 312-336 | none |
| STATE-004 | A request made while not `open` is queued. After the next hello the status listeners run first (their new requests go out immediately), then the queue is flushed in order, skipping aborted entries and stopping if the socket changed. | ws:130-131, 249-258 | ws.test.ts › notifies open status before flushing queued requests… |
| STATE-005 | On disconnect the status becomes `closed` first, then only requests already sent are rejected with code `disconnected`. Queued, never-sent requests survive to the next connection. | ws:208-227 | ws.test.ts › notifies open status before flushing queued requests… |
| STATE-006 | `reconnected` is true for every `open` after the first one. | ws:247-248 | HostTransport.test.ts › is open only while both connections are… (composite); none for WsTransport itself |
| STATE-007 | Backoff: `min(maxBackoff, 500 × 2^attempts) × (0.75 + random/2)` ms; `maxBackoff` is 15 s. | ws:19, 218-219 | ws.test.ts › keeps exponential backoff when connections drop shortly after hello and resets once stable |
| STATE-008 | A connection to a host that the window does not show uses 60 s as `maxBackoff`. | client:10-11, 29 | none |
| STATE-009 | `attempts` resets to 0 only after a connection stayed open for 15 s. | ws:20, 242-246 | ws.test.ts › keeps exponential backoff… |
| STATE-010 | A socket that has not completed hello within 12 s is dropped. | ws:21, 235 | none |
| STATE-011 | Heartbeat: `app.ping` 25 s after the last received frame; no frame within 8 s closes with code 4000. Any incoming frame postpones the ping, or re-arms the 8 s timer while one is outstanding. The ping reply is consumed internally. A socket that is no longer OPEN at ping time is disconnected. | ws:22-25, 179-206, 325-329 | ws.test.ts › extends heartbeat on server activity and closes with 4000 only after 8s silence |
| STATE-012 | `online` probes at once and resets backoff. `focus`, `pageshow` (persisted) and becoming visible probe an open socket only if idle for over 2 s; on a closed one they reconnect now, except when `attempts >= 2` and a retry is already scheduled. While `connecting` they do nothing. | ws:74-85, 154-172 | ws.test.ts › probes immediately on online event even right after recent server activity (online only) |
| STATE-013 | `stop()` removes its window/document listeners and timers, clears the queue and rejects every pending request with `disconnected`. | ws:87-95 | none |
| STATE-014 | An abort signal removes the request from pending and from the queue and rejects with AbortError. Nothing is sent to the server. | ws:101-133 | none |
| STATE-015 | Frames are handled strictly in arrival order: while a binary (gzip) frame is decoding, later text frames wait behind it. Text is handled synchronously when nothing is decoding. Frames of a replaced socket are dropped. | ws:268-304 | ws.test.ts › negotiates gzip compression and preserves frame order… |
| STATE-016 | A gzip decode failure disconnects. A handler or listener exception on the asynchronous path is logged and the socket stays open. Unparseable JSON is ignored. | ws:283-299, 319-323 | ws.test.ts › keeps the socket open when an event listener throws on a compressed frame |
| STATE-017 | `{"event":"app.resync"}` is not delivered to event listeners. If the socket is `open` it re-emits status `open` with `info: null, reconnected: true`, so resync and reconnect share one reload path. It is ignored otherwise. | ws:337-340 | HostTransport.test.ts › passes on the host's request to reload… (fake transport); none for ws.ts |
| STATE-018 | Unknown fields are ignored; unknown events reach listeners, which ignore them. | ws:341-343; docs/API.md | none |
| STATE-019 | **Ordering invariant.** A `threads.open` or `threads.rollback` result must be applied before the next frame is processed. The core queues the response and then the replayed events; the web client relies on JS microtask order. A Rust client that splits responses and events onto separate channels must preserve this or buffer events. | server:735-762; rpc:204-218; ws:268-344; store:1855-1881 | none |

### 1.2 Authentication and session storage

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-020 | A `#token=` URL fragment is taken once and removed from the address. Bootstrap: exchange it (`/api/auth/local`), then check `/api/auth/session`; success starts sync, `null` shows pairing, an exception shows retry and keeps the token. | session:17-22; `apps/web/src/App.tsx:24-46` | none |
| STATE-021 | Each auth request, including reading the body, times out after 15 s (`TimeoutError`). | ws:26, 367-379 | none |
| STATE-022 | `local()`: 429 and 5xx throw (retryable); other non-2xx return `{ok:false}`; success stores the session. `pair()`: success requires a string `session`; failure returns status and server message. Non-JSON bodies count as empty. | ws:389-436 | none |
| STATE-023 | Session lookup order: tab storage, then persistent storage (only on HTTPS or non-loopback pages), then memory. A remembered remote session goes to persistent storage and is removed from tab storage. Storage errors fall back silently. | session:7-9, 24-59 | none |
| STATE-024 | A 401 clears only copies equal to the rejected session, plus that session's paired-device draft key. | ws:410-413; session:61-82 | none |
| STATE-025 | A client-proposed pairing session is 16 + 32 random bytes as `hex32.hex64`. The pairing page reuses it on retry. | session:11-15; comp/PairingPage.tsx:59 | none |
| STATE-026 | On every `closed` status the session is re-checked. `null` sets `authLost`. A paired remote client also wipes drafts, outgoing, unconfirmed flags, notices, side drafts and send attempts and stops persisting drafts. A failed check changes nothing. | store:1116-1130 | none |

### 1.3 Multi-host transport (`HostTransport`)

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-027 | The shown host is fixed for the life of the page (`?host=` must match `^[0-9a-f]{16}$`). Switching reloads, so no state crosses hosts. | ahosts:1-20 | none |
| STATE-028 | With a shown host, `client()` is a composite of the device connection (serving core) and the host connection. | client:36 | none |
| STATE-029 | Composite status: `open` only if both are open; `closed` if either is closed; else `connecting`. Duplicate states are not re-emitted. `info` is the last one the host reported; `reconnected` is true after the first composite open. | HT:32-53 | HostTransport.test.ts › is open only while both connections are, and reports the host's details |
| STATE-030 | A host that reports `open` again while the composite is open (resync) is passed through. A device resync is swallowed. | HT:33-37 | HostTransport.test.ts › passes on the host's request to reload, but not the serving core's |
| STATE-031 | Device methods: `voice.*`, `prefs.*`, `push.*`, `remote.*`, `hosts.*`, `app.notify`, `app.setBadge`, `app.checkUpdate`, `app.installUpdate`. All others go to the host (including `app.presence`, `storage.*`, `fs.*`). | HT:4, 90-97 | HostTransport.test.ts › keeps this computer's features local and sends the rest to the host |
| STATE-032 | Device events: `voice.progress`, `update.progress`, `remote.updated`, `hosts.updated`, `app.navigate`, taken from the device only. All others are taken from the host only. | HT:5, 80-88 | HostTransport.test.ts › takes each kind of event from its owner only |
| STATE-033 | `settings.get`/`settings.update` merge both sides. Device keys: `voice`, `notifications`, `notificationsEnabled`, `closeToTray`, `externalEditor`, `remoteResume`, `port`. A patch is split by owner. A patch of only device keys reuses the cached host settings, so it works while the host is offline. | HT:6-14, 91-116 | HostTransport.test.ts › merges settings and changes each part where it belongs |
| STATE-034 | Because `update.progress` is a device event, the shown host's own update progress is subscribed separately on the host connection. | store:1106-1108 | none |

### 1.4 Startup, list loading and merging

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-035 | `startSync` runs once; it subscribes to events and status before `start()`. | store:1086-1152 | none |
| STATE-036 | On the first `info`, stored drafts are restored (before `app` is set). Index error (`AppInfo.indexError`) is toasted once per page. | store:1114-1115, 1144-1147 | none |
| STATE-037 | `deviceReady` (serving core answered): set `device`; a remote client with `?host=` is redirected to the plain page; a remote client syncs push; a local client loads `hosts.list` and, when showing another host, `deviceSettings`; badge recomputed. | store:1203-1222 | none |
| STATE-038 | Every `open`: report presence, then `syncLists`. On `reconnected` also refresh storage and force-reopen every thread in `open`. | store:1132-1150 | eventGap.test.ts covers reopen on gap only; none for reconnect |
| STATE-039 | `loadLists`: agents (independent, error toast); projects, settings, voice in parallel (settings and voice failures tolerated); preferences loaded the first time, later flushed; if no longer `open` stop; then threads. | store:886-906 | none |
| STATE-040 | Initial-list waiters are released when lists completed, or failed with anything but `disconnected`. Non-forced opens wait for this. | store:1036-1052, 1134-1143, 1847-1854 | none |
| STATE-041 | Agent list requests are de-duplicated while in flight; `refresh` always issues a new one. | store:867-884 | none |
| STATE-042 | Preferences: stored core values win over the local cache but unsent local changes win over both; an empty core store gets the local cache uploaded. Unread marks from storage and memory are unioned. A failed load is retried on the next list load. | store:1016-1034; prefs:263-277 | none |
| STATE-043 | `prefs.set` replaces the whole object: all writers share one copy per core, loaded before the first save. A load overtaken by a write does not overwrite memory. Pushes are debounced 300 ms (immediate for filters) and flushed on unload. | corePrefs:6-51; prefs:231-259, 279-280 | hosts.test.ts › announces questions, failures and completions once (merge keeps other keys) |
| STATE-044 | With a shown host, `agentOptions`, `filters`, `lastAgent`, `lastProject`, `projectExpanded`, `sidebarGroupsOpen`, `unreadCompleted` are stored on the host core; the rest on the device core. | prefs:172-190; store:1019-1028 | none |
| STATE-045 | Filters are sanitised: unique non-empty agent ids, known sources only, booleans only when `=== true`. Unread marks are sanitised to `{id: true}`. | prefs:85-97, 336-343 | none |
| STATE-046 | Root list params: `includeArchived: true`, `includeChildren: false`, `includeInternal = showInternal`, `sources` only when non-empty. First page 500; per-project page 200. | store:767-768, 930-939 | none |
| STATE-047 | `loadThreads` fetches `threads.list` and `threads.active` together. `threads.active` failing with `not_found` (older host) counts as empty. A newer load makes an older one discard its result. | store:769-783 | none |
| STATE-048 | Merge after load, in order: (1) keep children of open parents; (2) keep previous root threads that need attention or are live; (3) add open threads in that state not removed during the load; (4) page results; (5) active results where absent; (6) re-apply any summary updated after the load began. Threads removed during the load are never re-added; a summary newer than the load start beats the fetched one. Excluded Codex threads are dropped. | store:821-837 | none |
| STATE-049 | Unread verification: unread ids not in page or active (and not updated during the load) are searched in up to 4 extra pages of 500 (all roots, internal included). The scan is "complete" if the first page was unfiltered and had no cursor, or a scan reached the end. A found thread that is archived, a child or excluded loses the mark; a not-found one loses it only if the scan completed or it was removed; otherwise the previous entry is kept. | store:786-865 | none |
| STATE-050 | A load sets `threadsLoaded`, `threadsCursor = page.nextCursor` and resets all per-project cursors. It replaces the map without raising transition alerts. | store:857-865 | none |
| STATE-051 | `mergeSummaries`: drop excluded Codex threads; raise transition alerts against the old value; store; stamp a monotonic version; forget removal stamps; copy into the open thread's `summary`; archived threads lose their unread mark. | store:581-606 | toolBodies/eventGap tests do not assert it; none |
| STATE-052 | Flat "load more" merges the next page and replaces the cursor. Project paging keeps a cursor per path: absent = not paged, `null` = done. One `loadingMore` flag blocks both. | store:2476-2512 | none |
| STATE-053 | Changing `showInternal` or `sources` reloads threads (only once prefs or lists are loaded). Other filters are applied locally. | store:2594-2602 | none |
| STATE-054 | Children of a parent are fetched with `parentId`, `includeChildren/Internal/Archived`, limit 100. A request during an in-flight fetch marks it dirty and it loops once more. | store:941-973 | none |
| STATE-055 | Missing children are fetched when a tool call names unknown `childThreadIds` (each id tried once until it appears or the fetch fails) or when `childCount` grew beyond what is known. After open/snapshot: fetch all if `childCount > 0`, else check the items. | store:975-1014, 1884-1889, 1303-1308 | none |

### 1.5 Thread open, subscription, sequence numbers

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-056 | `openThread(force=false)` returns at once if the thread is already open; a non-forced call joins an in-flight open. Every call that proceeds takes a new generation; late results of older generations are dropped. | store:1655-1656, 1840-1856 | eventGap.test.ts › catches up after missed events while the answer keeps streaming (in-flight dedupe on gaps) |
| STATE-057 | Open params: `limit: 200, collapsed: true`. The result replaces the local copy: items sorted by ordinal, `queue ?? []`, `sideAnswers ?? previous`, `scrollSignal` kept, `loadingOlder` false. Any loaded older pages and history window are discarded. | store:1855-1881 | eventGap.test.ts › catches up… |
| STATE-058 | A failed open is toasted unless it is `disconnected`, or it is a current-generation `not_found` for the thread reopened at launch (then go to the empty view silently). The error is always rethrown. | store:412-419, 1891-1897 | none |
| STATE-059 | `thread.event`: ignored if the thread is not open or `seq <= thread.seq`. If `seq != thread.seq + 1`, force-reopen unless an open is already in flight; never apply the gapped event. Otherwise set `seq`, then apply. | store:655-668 | eventGap.test.ts › catches up after missed events while the answer keeps streaming |
| STATE-060 | Views reference-count threads: `retain` increments, cancels a pending close and opens; `release` at zero closes after one tick unless retained again. | store:1905-1922; comp/chat/ThreadView.tsx:71-82; comp/RightDrawer.tsx:169-172 | none |
| STATE-061 | `close`: while an open is in flight, mark "close after open"; else drop the copy and send `threads.close`. When the marked open resolves, send `threads.close` and do not store the result. A marked open still waiting for initial lists is cancelled without a request. | store:1850-1862, 1924-1935 | none |
| STATE-062 | A disconnected open failure in the thread view is retried when the connection is open, at most 2 times (reset on success or thread change); when exhausted the remembered last thread is cleared. | comp/chat/ThreadView.tsx:56, 62-101; store:1822-1838 | none |
| STATE-063 | `applySnapshot` (rollback) bumps the generation, replaces the copy, increments `scrollSignal` and updates `threads[id]`. | store:1281-1309 | none |

### 1.6 Applying events

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-064 | `item_added`/`item_updated`: upsert by id (replace in place; unknown id is appended and re-sorted by `ordinal`). Applies to the live tail only, not the detached history window. | store:477-488, 610-612 | eventGap.test.ts (indirect) |
| STATE-065 | A `request` item with a resolution forgets saved question progress. A `tool_call` with child ids triggers the missing-children check. | store:613-616 | questionProgress.test.ts › survives a reload until the question is settled (forget) |
| STATE-066 | `text_delta` appends to `text` of the matching `agent_message` or `reasoning` item; otherwise ignored. The final text arrives with `item_updated`. | store:618-626 | eventGap.test.ts (indirect) |
| STATE-067 | `summary` goes through `mergeSummaries`; a grown `childCount` triggers a child fetch. | store:627-634 | none |
| STATE-068 | `options`, `commands`, `usage`, `queue`, `side_answers` replace the whole value. | store:635-649 | none |
| STATE-069 | `threads.removed`: delete thread, open copy, draft, outgoing, notices, unconfirmed flag, send attempt, side draft and questions, unread mark; record a removal version; rewrite draft storage without them; leave the view if it showed one. | store:675-712 | none |
| STATE-070 | `agents.updated` replaces the list; `agents.changed` replaces or appends one; `agents.optionsChanged` bumps a per-agent revision that makes the new-thread page re-read options. | store:713-730; comp/chat/NewThread.tsx:74, 225 | none |
| STATE-071 | `projects.updated`, `remote.updated` replace; `storage.updated` also updates `app.quickChatDirs` (`quickChats.path` then earlier paths). | store:731-739, 2564-2569 | none |
| STATE-072 | `voice.progress` stores progress; `done` refreshes voice status. `update.progress` feeds the update state. `index.progress` is ignored. | store:747-755 | none |
| STATE-073 | An `app.resync` delivered as an event reloads lists and force-reopens all open threads. With `WsTransport` this branch is unreachable (STATE-017). | store:756-759 | none |

### 1.7 Pagination, history window, lazy tool bodies

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-074 | Constants: history page 500, max loaded items 4000, detached window max 3500, concurrent tool-body reads 4 per call. | store:489-498 | toolBodies.test.ts (the read limit) |
| STATE-075 | The thread view shows the history window when present, else the live tail. | store:62-81, 473-475 | none |
| STATE-076 | `loadOlder` skips when no more, already loading either way, or `keepLatest` while detached. Result is dropped if the generation changed, or the first item or window mode changed. New items are de-duplicated and prepended. | store:1937-1983 | none |
| STATE-077 | Exceeding 4000 (or already detached) makes a window of the oldest 3500; the tail keeps only newer items (`hasMore` true). Skipped if the reader no longer wants it, or `keepLatest`. | store:1949-1972 | none |
| STATE-078 | `loadOlder` returns loaded/failed/skipped; errors toast only if still wanted and current. Missing children of the new page are checked. | store:1974-1982 | none |
| STATE-079 | `loadNewer` reads between the window's last and the tail's first ordinal (`after` and `before`). When nothing is left (`hasMore` false) window and tail are joined and the window removed; else the window keeps its newest 3500. Result dropped if the boundaries moved. An empty window or tail just follows latest. | store:2017-2062 | none |
| STATE-080 | `followLatest` discards the window. Sending does the same and bumps `scrollSignal`. | store:2013-2015, 2129 | none |
| STATE-081 | `loadThrough(ordinal)`: no-op if the window has it; follow latest if the tail covers it. Else read before `min(tail, ordinal+251)`, re-read before `ordinal+1` if the page starts after it; merge into the tail when adjacent and under 3500, else open a window and keep the last 200 tail items. | store:2064-2095 | none |
| STATE-082 | Scroll triggers: auto-load older within max(600 px, 3 screens) of the top with upward intent; auto-load newer only in a released window heading down, or when it does not fill the viewport; a short latest page is prefilled up to 3 pages without detaching; a saved scroll anchor backfills up to 3 pages; a failed or empty page stalls until retried. | comp/chat/timelineScroll.ts:8-50; comp/chat/Timeline.tsx:1224-1295, 1558-1575 | timelineScroll.test.ts (§3.2) |
| STATE-083 | Collapsed calls carry one `omitted` content block. `loadToolBody` reads `threads.item`, shares in-flight reads per (thread, item), and replaces the item only while it is still collapsed, in tail and window. A call that changed during the read stays collapsed with the body just read behind its summary, and an open row reads it again. `loadToolBodies` starts the first 4; the view calls again as they arrive; errors show with Retry. | store:1985-2011; comp/chat/subagent.ts:6-10; comp/chat/toolBody.tsx:10-33 | toolBodies.test.ts › reads a file's many edits without using up the connection's requests |
| STATE-084 | Export reads all history backwards from the live tail in pages of 500, de-duplicating by id, and fails if a page does not move back. | `apps/web/src/lib/exportThread.ts:10-31` | none |

### 1.8 Optimistic send, receipts, cancel

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-085 | Send is allowed with text or images, when not read-only, not `sendBlocked` (sign-in, unknown remote folder, missing folder, options loading, missing model), not a thread-leaving command, not already sending. A `/btw` message goes to side questions and must be text only. | comp/chat/Composer.tsx:573-596; comp/chat/NewThread.tsx:345-352 | none |
| STATE-086 | `sendDraft` removes the draft at once and creates `outgoing[key]` `{id, draft, since, stage: uploading, starting: !live, after}`; `after` is null when status is running or awaiting input, else the last user-message ordinal (-1 if none). | store:2112-2129 | none |
| STATE-087 | Content order: text block if non-blank, image refs, then a `file` block for each mention whose `@path` is still in the text. | store:2131-2142 | none |
| STATE-088 | Stages: uploading → requested → delivered. When the thread was running the entry is removed on success; otherwise it stays `delivered` up to 5 s. If the entry changed or vanished while uploading, nothing is sent. | store:1354-1355, 2130-2145 | none |
| STATE-089 | `isSending` = entry exists and is not delivered. The pending bubble shows only when `after != null` and no newer user message exists. | store:1442-1456 | none |
| STATE-090 | Failure returns the message to the composer above anything typed since (and drops the receipt if something was typed). Errors toast, except `cancelled`. | store:1464-1475, 2146-2150 | draftStorage.test.ts › puts a returned message above what was typed since (join only) |
| STATE-091 | Receipt: reuse the previous attempt id with `recoverOnly: true` if it was restored from storage or has the same target; otherwise a new id. Target is the thread id, or `JSON[agentId, cwd, sorted options]` for a start. The attempt is persisted (and awaited on desktop) before the request. | store:1597-1606, 1623, 2172-2176, 2213-2216 | none |
| STATE-092 | A `disconnected` failure retries the same id with `recoverOnly: true`, repeatedly; the retry waits in the transport queue. | store:1610-1621 | websocket.rs (server side); none client side |
| STATE-093 | `delivery_unknown`: keep the attempt, set `unconfirmedDrafts[key]`, throw a localised message; the draft comes back (STATE-090). | store:1631-1641 | none |
| STATE-094 | Any other outcome deletes the attempt (and persists) and clears the unconfirmed flag; success clears the flag too. | store:1624-1630, 1642-1653 | none |
| STATE-095 | The unconfirmed banner also clears when the draft changes or the user dismisses it. "Resend anyway" deletes the attempt (new id) and submits. | store:2632-2636, 2705-2720; comp/chat/Composer.tsx:646-667 | none |
| STATE-096 | Editing a draft (text, attachments or mentions) while not sending discards its attempt, so the next send gets a new id. | store:2623-2628 | none |
| STATE-097 | `cancelSend`: while uploading, just return the draft. While requested, mark the attempt taken back, call `threads.cancelSend`; unmark if `cancelled:false` or the call fails (toast). A marked attempt that then fails for any reason counts as `cancelled`. Offered only while connected and the bubble shows. | store:1352-1353, 1616, 2153-2170; comp/chat/Composer.tsx:218, 621-625 | websocket.rs (server side) |
| STATE-098 | New thread: merge the returned summary, copy `outgoing` to the new thread id as delivered with `after: -1` (5 s), navigate only if still on that new page; otherwise send `threads.close` when no view holds it. The `new/…` entry remains until its own 5 s timer. | store:2212-2231 | none |
| STATE-099 | Fork: add the summary, optionally restore a draft into it, navigate. Errors toast. | store:2178-2193 | none |
| STATE-100 | Rollback: restore the message into the composer first; on success apply the snapshot and refresh Git status; on `bad_request, busy, background_work, not_found, not_resumable, auth_required, unauthorized` with the draft untouched, restore previous draft, attempt and flag. `background_work` is not toasted (caller asks to confirm). | store:2337-2368 | none |

### 1.9 Queue, steer, interrupt

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-101 | Steer versus queue is decided by the core only (`capabilities.midTurnInput` and the session). The client shows the queue from open result and `queue` events; `midTurnInput` only changes the send tooltip. | sessions:1589-1630; comp/chat/Composer.tsx:1017 | websocket.rs; sessions.rs › a_queue_outlives_the_session_and_goes_out_after_the_next_message |
| STATE-102 | Taking a queued message back (`threads.cancelQueued`) is shared per (thread, queueId): a second caller gets nothing, so content returns once. `cancelled: null` returns nothing. | store:1685-1698 | stopQueue.test.ts › returns a message once when it is cancelled and stopped at the same time; › does not return a message the agent already took |
| STATE-103 | Cancel-queued restores content to the draft and focuses the composer at the end. | store:2195-2210 | stopQueue.test.ts (restore) |
| STATE-104 | Stop takes back all queued messages first (tolerating failures), restores them in original order above typed text, then calls `threads.interrupt`. | store:2233-2245 | stopQueue.test.ts › returns queued messages to the composer in order when the turn is stopped; › still stops the turn when a queued message cannot be taken back |

### 1.10 Drafts and attachments

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-105 | Draft key: thread id, or `new/<normalised cwd>`, or `new`. An empty draft (no text, attachments, mentions) is deleted. | store:113-118, 2623-2640 | none |
| STATE-106 | Retargeting a new-thread draft to another folder is refused if the source has a receipt or outgoing entry or the destination has a draft; a stored destination draft wins over moving. | store:2604-2621 | none |
| STATE-107 | Joining two drafts: non-blank texts separated by a blank line, attachments concatenated, mentions unioned. | dstore:27-37 | draftStorage.test.ts › puts a returned message above what was typed since |
| STATE-108 | Restoring a sent message: join text and file mentions above the current draft, rebuild images from inline data, upload them; returns false if any image had no data. | store:2642-2656 | stopQueue.test.ts (text only) |
| STATE-109 | Stored form keeps text, mentions, uploaded image refs `{ref,mimeType,size}`, a count of unuploaded images and the pending receipt. A draft with neither text nor uploaded image is not stored. | dstore:50-77 | draftStorage.test.ts › keeps references to uploaded images and counts the others; › keeps a draft that is only an uploaded image |
| STATE-110 | Reading tolerates malformed entries and old formats. | dstore:79-93 | draftStorage.test.ts › reads drafts saved before images were kept and ignores malformed ones |
| STATE-111 | Limits: 50 drafts, 256 KiB each, 1 MiB total (UTF-8 of JSON); newest kept; an oversized one is skipped without evicting others. The changed draft moves to newest. | dstore:1-25; store:1415-1427, 1566-1570 | draftStorage.test.ts › the six `keepRecentDrafts` cases |
| STATE-112 | An outgoing message not yet delivered counts as a draft (joined above typed text) so a restart keeps it, with its receipt when nothing else was typed. | store:1434-1440 | none |
| STATE-113 | Backends: desktop recovery file (embedded core), else persistent storage `verre:drafts[:host]` for the local page; tab storage keyed by paired session id for a remote device (nothing if the session format does not match). | store:1356-1359, 1392-1432, 1535-1585; session:30-33 | none |
| STATE-114 | Restore never overwrites a draft already typed; a legacy `new` entry with a start receipt moves to `new/<cwd>`; restored receipts are flagged `restored`; lost images set `imagesLost`. | store:1370-1409 | none |
| STATE-115 | Draft notices: `notKept` when storing fails or the draft exceeds limits, cleared when kept or emptied; `imagesLost` cleared when an image is added or dismissed. | store:1361-1368, 1587-1595, 2631, 2701-2703 | none |
| STATE-116 | Desktop recovery: `{threadId, drafts, hosts{id:{threadId,drafts}}}`; migrated once from browser storage and removed there only after the file write; writes are serialised, debounced 350 ms, immediate on route change, empty draft, pending receipt, and on unload/blur. Removed hosts are pruned. | store:262-350, 1224-1232, 1575 | `crates/verre-core/src/home.rs` › desktop_recovery_handles_roundtrip_and_corrupt_file (file only) |
| STATE-117 | Images upload as soon as attached (one upload per attachment id). If no draft holds it any more, the uploaded ref is deleted. | store:1532, 2658-2671 | none |
| STATE-118 | Upload failures: `tooLarge`/`notImage` are final (drop and toast); others retry at send time. | store:120-127, 2673-2683 | none |
| STATE-119 | Restored images load previews lazily; `gone` drops the image and sets `imagesLost`. | store:1533, 2685-2699 | none |
| STATE-120 | Images no draft or outgoing message holds are deleted on the core and their object URLs revoked (a shared ref is kept). | store:1477-1489, 1090-1093 | none |
| STATE-121 | Attachment HTTP: bearer session, 10 min timeout; 404 `gone`, 413 `tooLarge`, 415 `notImage`, else `other`/`network`. Limits 20 MiB per image, 24 MiB per message; PNG/JPEG/GIF/WebP. Message blocks are `{type:image, data:null, uri:"verre-attachment:<id>"}`. A local file for a remote host is read through the local core first. | attach:8-80 | `attachments.rs` › only_supported_images_within_the_limits_are_taken (server) |

### 1.11 Status, attention, failures, unread, alerts

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-122 | Busy = `running` or `awaiting_input`. | tstate:7-12 | threadState.test.ts › $status with unseen failure $unseenFailureId |
| STATE-123 | Unseen failure = status `error` with non-null `unseenFailureId`. | tstate:14-16 | same; › forgets a failure once it has been seen |
| STATE-124 | Attention order: `awaiting_input` → input; unseen failure → error; `running` → running; `openQuestion` and not archived → input; else none. | tstate:18-29 | threadState.test.ts › asks for an answer after the turn ended, without counting as busy |
| STATE-125 | Excluded Codex thread: agent `codex` and (source `cloud`, or origin `chatgpt` or a cloud/remote catalog). Never stored, listed or announced. | tstate:31-38 | hosts.test.ts › ignores child, archived and unlisted threads; `storage.rs` › excludes_legacy_codex_web_and_remote_stubs_from_lists_and_search |
| STATE-126 | Catalog stub: origin starts `Codex desktop catalog (` (hidden unless `showInternal`). | store:908-910 | none |
| STATE-127 | Transition alert: only when status changes on a root thread: to `awaiting_input` → input; to unseen failure → error. A new failure id without a status change does not alert. Archived is not checked. | tstate:40-48 | hosts.test.ts › announces questions, failures and completions once |
| STATE-128 | Completion counts for root, not archived, not excluded threads. | tstate:50-53 | hosts.test.ts › ignores child, archived and unlisted threads |
| STATE-129 | Shown host alerts need `threadsLoaded` and a previously known value. | store:553-560 | none |
| STATE-130 | `thread.completed` (the only source of "finished"): if threads loaded, counts, and current copy not archived: mark unread unless visible, then alert. | store:544-551 | hosts.test.ts (HostWatch variant); none for store |
| STATE-131 | Visible = route is that thread and the document is not hidden. | store:519-522 | none |
| STATE-132 | Alert: honour `onComplete/onInput/onError`; `backgroundOnly` suppresses the visible thread; sound per mode; OS popup only for a local device via `app.notify` with `threadId`, optional `hostId`, body suffixed by host name. | store:524-542 | none |
| STATE-133 | Settings defaults: mode `notifications`, sound `glass`, all kinds on, `backgroundOnly`, badge on, scope `attention`, clear `on_thread_open`. Legacy `notificationsEnabled:false` with no block → `off`. The same chime kind within 400 ms is skipped. | notif:4-28, 154-165 | `lib/notificationAudio.test.ts` › preserves the 400 ms per-kind debounce (chime only) |
| STATE-134 | Unread marks: set by completion (not visible) or Mark unread; persisted in prefs `unreadCompleted`. | store:562-579 | hosts.test.ts (HostWatch) |
| STATE-135 | Cleared by navigating to the thread (including back/forward), by the window becoming visible or focused on it, by archive, removal, verification (STATE-049), or Mark read. | store:572-579, 597-600, 699-702, 1163-1178, 1700-1703, 1797-1799 | none |
| STATE-136 | Marking the open thread unread keeps it unread (focus does not clear it) until the user leaves and returns. | store:562-563, 1176, 1263, 1807-1812 | none |
| STATE-137 | Undoing an archive restores the mark it had, unless the thread is archived, a child, visible or already unread. | store:1801-1805; comp/ThreadMenuActions.tsx:53-67 | none |
| STATE-138 | Failure acknowledgement is an explicit menu action. Send `failureId`; merge the reply only if the current id still equals it. | store:2293-2301; comp/sidebar/Sidebar.tsx:145-152 | none client side |
| STATE-139 | Badge: count root threads with input attention, plus (scope `attention`) unarchived unread ones, de-duplicated; tone `input` if any input, else `attention`; disabled → 0. | notif:195-213 | notifications.test.ts › computeBadgeState cases |
| STATE-140 | Other hosts add `awaiting` (tone input) and, for scope `attention`, `unread`. | notif:215-226 | none |
| STATE-141 | Clear-on-focus mode: after focus the unread part counts as empty until a new unread arrives (here or on another host). | store:565-566, 1064-1074, 1101, 1166-1174 | none |
| STATE-142 | Badge is sent only when `count:tone` changes; desktop shell, local, connected → `app.setBadge`, else favicon. Recomputed on every store or host change and after `deviceReady`. | store:1061-1084, 1220-1221 | none |
| STATE-143 | Sidebar Active set: root, (needs attention or unread), not a catalog stub, (busy or `showArchived` or not archived), (live or not internal or `showInternal`). Order: input, error, running, other; then newest. | store:506-512, 912-928 | none |
| STATE-144 | Keyboard order = Active list, then remaining roots by recency filtered by scope, archived, agents, sources, internal (or source `exec`), stubs, hidden projects, disabled agents. Cycling wraps; Alt+N indexes the Active list. | store:1315-1347, 1751-1765; comp/sidebar/Sidebar.tsx:1027-1082 | none |
| STATE-145 | Hidden project hides threads whose normalised `cwd` equals it, not subfolders. | store:2772-2784 | `service.rs` › search_follows_list_visibility_and_weights_archived_down (core search only) |

### 1.12 Presence

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-146 | Report `app.presence {visible}` after every open and on visibility or desktop-tray changes; visible = document visible and not hidden in tray. Failures ignored. | store:1132-1133, 1179-1186, 1253-1258 | none |
| STATE-147 | Connections to hosts not shown report `visible: false` on every open. | shosts:58-64 | hosts.test.ts › counts what waits without announcing what was already there |
| STATE-148 | Core: a client silent for 75 s is not on screen. Never reported counts as on screen for background work but never suppresses a push. | presence:14-58 | `presence.rs` › tracks_visibility_per_client_and_device; › a_hidden_client_keeps_open_threads_from_counting |
| STATE-149 | Core: any request refreshes `heard_at` (`app.presence` sets it itself); requests other than ping and presence count as use; joining or returning wakes history refresh. | server:613-618; presence:92-126, 201-239 | `presence.rs` tests |

### 1.13 Other hosts (`HostWatch`) and switching

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-150 | Watch every saved host not shown, plus the serving machine when another host is shown. | shosts:157-182 | hosts.test.ts (suite) |
| STATE-151 | On each open (and resync): load `threads.active` and that core's prefs; a newer load wins; events are ignored until the first load. | shosts:76-94 | hosts.test.ts › counts what waits without announcing what was already there |
| STATE-152 | First load alerts nothing. Later loads alert new input/error, then report as completed the previously running threads no longer active. | shosts:80-89 | hosts.test.ts › catches up on what finished or asked while the connection was down |
| STATE-153 | Events: upserts track root, non-excluded threads needing attention; a previously unknown thread is compared with `idle` (so it can alert); archived threads are forgotten. | shosts:96-119, 155 | hosts.test.ts › announces questions, failures and completions once |
| STATE-154 | Completion marks unread in that core's prefs (merged save), clears the focus-cleared state and alerts, with no visibility check. Removal forgets. | shosts:121-139 | same |
| STATE-155 | Activity: `awaiting` = tracked threads with input attention; `unread` = unread ids not in awaiting; published only on change. | shosts:141-153 | hosts.test.ts › counts what waits… |
| STATE-156 | A removed host: stop watch, close connection, forget prefs copy and `verre:{prefs,drafts,last-thread}:<id>`; if it is shown, switch to local. | shosts:165-195; store:1233 | hosts.test.ts › stops following a host that was removed |
| STATE-157 | Shown host not answering: ask `hosts.check` at most every 5 s; keep the answer only while still not open; clear on open. | shosts:201-215; store:1112-1113 | none |
| STATE-158 | Switching: ignore if already switching; flush prefs and recovery; wait for saves at most 1.5 s; reload at the new URL (optionally a thread). | store:1236-1251 | none |
| STATE-159 | `app.navigate`: same host → open thread; other → switch host with thread. A service-worker `verre:open-thread` message also navigates. | store:740-743, 1187-1192 | none |

### 1.14 Navigation and view state

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-160 | Routes: empty, thread, new (`project`, `agent`), settings (10 sections; unknown → general). Other query parameters are preserved. | store:134-151, 233-260 | none |
| STATE-161 | A root launch reopens the last thread; in a hidden window this waits until visible and the view is still empty. Settings routes do not change the remembered thread. | store:352-410 | none |
| STATE-162 | Route change closes the mobile sidebar, closes child/children/side drawers on view or thread change, and closes find on another thread. | store:1261-1276 | none |
| STATE-163 | Back/forward stay within the app using an index and maximum kept per tab. | store:1660-1683, 1705-1737, 1153-1165 | none |
| STATE-164 | Find keeps the query when reopened on the same thread and bumps `focus`; editing the query drops the target. | store:2097-2110 | none |
| STATE-165 | Find results: ignore stale replies; on refresh keep the active occurrence if it still exists. | comp/chat/threadFind.tsx:222-250 | none |
| STATE-166 | Project expand/collapse is stored as an explicit choice. | store:2553-2558 | none |

### 1.15 Thread, project and agent actions

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-167 | `setOption` is optimistic; the reply applies only if options were not replaced meanwhile; on error force-reopen (same condition). Success only if the returned option shows the value, and only then is it remembered. | store:2253-2267; comp/chat/ThreadView.tsx:611-618 | none |
| STATE-168 | `respond` sends and toasts errors; state changes come from events. | store:2247-2251 | none |
| STATE-169 | `update` merges the returned summary; batch archive runs sequentially and reports failed ids and the first error. | store:2269-2278, 2518-2535 | none |
| STATE-170 | Delete sends the previewed child ids; leaves the view if shown; removal state comes from `threads.removed`. A failed delete re-reads the preview. | store:2280-2291; comp/DeleteThreadDialog.tsx:18-37 | none |
| STATE-171 | Attach is single-flight per thread with a success toast. Detach without force that fails `background_work` opens a confirm prompt; confirming retries with `force`. | store:2439-2468; comp/Shell.tsx:101-108 | none |
| STATE-172 | Terminal hand-off detaches a live thread first and stops if that fails. | comp/ThreadMenuActions.tsx:46-51 | none |
| STATE-173 | Side questions: add a pending entry; on success remove it and append a local answer unless the core already reported the same question and answer; on error keep it with the message. Clear removes pending ones and calls the core only if answers exist. Needs a resumable thread and capability; `/btw` is offered only without a native `btw`. | store:514-517, 2370-2418; comp/chat/ThreadView.tsx:592-596 | none |
| STATE-174 | Rewind files: refresh Git status after a real, successful rewind. | store:2420-2427 | none |
| STATE-175 | Git status and worktrees are single-flight per cwd; Git errors are kept beside the last good value and cleared by success; worktree errors are silent. Refreshed when a non-quick-chat thread is idle or errored. | store:1278-1279, 2303-2335; comp/chat/ThreadView.tsx:408-421 | changesStatus.test.tsx (both cases) |
| STATE-176 | Projects: add appends if new; remove re-lists and returns whether it is gone; update replaces by path. | store:2470-2474, 2536-2551 | none |
| STATE-177 | Storage: a status read overtaken by a write is discarded; a refresh during a read triggers one more read. | store:763-765, 2560-2592 | none |
| STATE-178 | Voice: install shows synthetic progress, a chosen non-cleanup model becomes active; failures clear progress and refresh. | store:2722-2769 | none |
| STATE-179 | Question progress: per host, tab storage, keyed by thread and request, valid only if question ids and texts match, newest 20 kept. | qprog:16-62 | questionProgress.test.ts (3 cases) |
| STATE-180 | Toasts: an identical visible error is not repeated; at most 4; 3 s info, 6 s error, 5.5 s with action. | toast:16-25 | none |
| STATE-181 | Updates: `device` and `host` states apart; manage if local or `manageHost`; auto-check 4.5 s after ready (local device, managed host), then every 6 h, or 30 min after a failure; one check at a time. | updates:26-70, 84-97 | updates.test.ts › lets this computer and management pairings update a machine; › keeps checking while the app stays open, but not for a paired device |
| STATE-182 | Updates: a new version after restart clears installing/progress/check; `restarting` keeps installing; `background_work` asks before `force`. | updates:49-59, 79-82, 99-110 | updates.test.ts › finishes when the machine comes back as the new version; › asks before stopping running work |
| STATE-183 | Updates: per-machine auto switch; announce each new device version once unless it will auto-install; offer the device first, a host only if it can auto-install. | updates:72-77, 116-139 | updates.test.ts › keeps each machine's switch apart; › offers this computer's update first… |

### 1.16 Core guarantees the client depends on

| ID | Rule | Source | Existing test |
|---|---|---|---|
| STATE-184 | Only `app.hello` is accepted first, within 4 s, with a valid session and protocol version 1; a second hello is refused. | server:318-361, 530-536; rpc:274-297 | websocket.rs |
| STATE-185 | At most 32 concurrent requests per connection; extra ones fail `busy`. | server:524, 630-635 | none (toolBodies.test.ts asserts the client stays under 8) |
| STATE-186 | `threads.close`, `prefs.set`, `app.presence` and self-revoke are processed inline, in order; others run concurrently. | server:619-652 | none |
| STATE-187 | Priority replies (`app.ping`, `app.presence`, `threads.close`, `prefs.get/set`, `projects.list`, `threads.list`, `threads.active`, `agents.list`, `settings.get`, `voice.status`, `remote.revokeDevice`, and `busy`) use a queue of 64 drained before the normal queue of 256. They can overtake earlier events. | server:56-57, 386-402, 456-473, 620, 760 | none |
| STATE-188 | gzip only for remote clients that declared it, frames of 4 KiB or more, on a blocking thread from 64 KiB; sent as text if not at least 64 bytes smaller. | rpc:289-293; server:51-52, 413-437 | `server.rs` › gzip_frame_compresses_text_and_keeps_small_or_incompressible_plain; › negotiated_gzip_compresses_only_remote_large_frames |
| STATE-189 | Send timeout 15 s plus 1 s per 64 KiB, at most 90 s; then the connection ends. Incoming messages up to 32 MiB. | server:53-55, 62, 404-411, 498-519 | `server.rs` › ws_send_timeout_scales_with_payload_size |
| STATE-190 | Each thread has its own `seq`, +1 per event; the last 256 events are retained. A connection gets events only for threads it subscribed (open, start, fork, rollback), only with `seq` above what it has. | sessions:24, 3487-3499; rpc:174-218 | websocket.rs |
| STATE-191 | After open/rollback the core replays events after the snapshot seq, after the response; if they are no longer retained it requests a resync. A superseded or closed open does not subscribe. | server:543, 622-643, 664-677, 736-753; rpc:204-218; sessions:755-760 | websocket.rs |
| STATE-192 | When the normal queue has 64 or fewer free slots, or the broadcast lags, list and thread events (including `thread.completed`) are dropped and one coalesced `app.resync` is sent. Responses are never dropped. `remote.updated`, `hosts.updated`, `app.navigate`, `storage.updated`, `voice.progress`, `update.progress` are not droppable. | server:56-59, 369-384, 582-592, 683-734 | `server.rs` › lagging_websocket_requests_resynchronization_without_closing; › burst_events_coalesce_resync_without_flooding |
| STATE-193 | `hosts.updated` and `app.navigate` are never sent to remote clients; `remote.updated` is rewritten per client. | rpc:175-182; server:690-694 | websocket.rs |
| STATE-194 | Client message ids are at most 128 bytes, scoped to the device; `recoverOnly` requires one. | rpc:157-172 | websocket.rs |
| STATE-195 | Start receipts: 256 per core process. A duplicate id waits for the same outcome; recovery without a receipt is `delivery_unknown`; a full table of pending starts is `busy`. The start continues if the socket closes. | rpc:47-79, 397-445 | websocket.rs |
| STATE-196 | Send receipts: last 256 accepted per live thread object. A known id acks without resending. `recoverOnly` waits behind an in-flight send, then answers success or `delivery_unknown` (also when the thread is not loaded). With an id the send survives the socket; without one it is aborted. | rpc:465-505; sessions:25, 1567-1586, 2664-2671 | websocket.rs |
| STATE-197 | `cancelSend` succeeds only before the message is committed to the agent; the pending request then fails `cancelled`. Shutdown fails pending sends with `busy`. | rpc:81-134, 415-421, 506-512; `crates/verre-agent-api/src/lib.rs:286-340` | websocket.rs |
| STATE-198 | Queue: at most 32 (`busy`); held after a session ends or refuses a queued message, until the next send; interrupt clears it. | sessions:1601-1630, 1685-1748, 1336-1346 | `sessions.rs` › a_queue_outlives_the_session…; › a_refused_queued_message_stays_queued_with_those_behind_it |
| STATE-199 | Status: pending blocking requests (or open questions during a run) → `awaiting_input`; `openQuestion` tracks unanswered non-blocking questions; entering `error` mints a new `unseenFailureId`, leaving clears it; acknowledge clears only a matching id; a typed message settles open questions. | sessions:2180-2190, 3341-3355, 3397-3418 | `sessions.rs` › an_open_question_outlives_its_turn_without_keeping_the_thread_busy; › a_typed_message_settles_open_questions |
| STATE-200 | `threads.active`: running, awaiting input, error with unseen failure, or open question; roots only; excluded Codex rows filtered in SQL (as are lists, search and lookups). | service:1967-1985; storage:54-56, 364-380 | `sessions.rs` › an_open_question_keeps_an_idle_thread_active_after_its_session_is_released |
| STATE-201 | `thread.completed` is published once per confirmed live turn end. | sessions:1224-1236 | websocket.rs |
| STATE-202 | Pages: cut at `limit` (default 200, max 2000) and 512 KiB, at least one item; `hasMore` follows the direction. Collapsed pages and events strip tool bodies over 1 KiB, also of running calls (`bodiesOnDemand`). | sessions:28-30, 1014-1090, 2673-2690; `collapsed.rs:9-60` | `sessions.rs` › find_visible_text_and_page_both_directions; › collapsed_pages_leave_finished_tool_bodies_to_be_read_on_demand |
| STATE-203 | Running tool-call updates are spaced by size; status changes go at once; held updates are flushed when due or the session ends. | sessions:33-35, 3420-3485 | `sessions.rs` › a_session_that_closes_leaves_no_output_held |

## 2. RPC methods and server events

### 2.1 Methods the client calls (all 77 in `protocol.ts`)

"Toast" means the error text is shown.

| Method | Caller | Client reaction |
|---|---|---|
| `app.hello` | ws:236-267 | Set `open`, `info`; flush queue |
| `app.ping` | ws:196-206 | Heartbeat; reply consumed |
| `app.presence` | store:1256, shosts:62 | Fire and forget |
| `app.notify` | store:540, comp/settings/SettingsView.tsx:2469 | Ignore errors (test button toasts) |
| `app.setBadge` | store:1080 | Ignore errors |
| `app.checkUpdate` | updates:89 | Store result; silent for auto checks, else toast |
| `app.installUpdate` | updates:103 | STATE-182 |
| `agents.list` | store:873 | Set agents; toast |
| `agents.refresh` | store:873, comp/SignIn.tsx:43, comp/settings/SettingsView.tsx:365 | Replace agents; sign-in refreshes on window focus |
| `agents.authenticate` | comp/SignIn.tsx:69 | Show url/code/message, then refresh; toast |
| `agents.options` | comp/chat/NewThread.tsx:136, 211, 249, 272 | Sequence-guarded; `needsSession` keeps partial options; `prepare` on request; `selected` for model-dependent choices; error state with retry |
| `agents.mentions` | comp/chat/Composer.tsx:67 | Cached 30 s per (agent, cwd); failure → empty, uncached |
| `projects.list` | store:890, 2539 | Replace projects |
| `projects.add` | store:2471 | Append if new |
| `projects.remove` | store:2538 | Re-list |
| `projects.update` | store:2546 | Replace by path; toast |
| `projects.archiveThreads` | store:2519 | Returned to caller (undo, failures) |
| `threads.list` | store:777, 800, 955, 2482, 2499 | STATE-047..054 |
| `threads.active` | store:778, shosts:78 | STATE-047, 151 |
| `threads.open` | store:1855 | STATE-056..058 |
| `threads.close` | store:1860, 1934, 2228 | Errors ignored |
| `threads.items` | store:1946, 2032, 2074, 2078; `lib/exportThread.ts:18` | STATE-076..084 |
| `threads.item` | store:1997 | STATE-083 |
| `threads.find` | comp/chat/threadFind.tsx:233 | STATE-165 |
| `threads.turns` | comp/chat/TurnRail.tsx:53 | Only while `hasMore`; older turns prepended to loaded ones; errors ignored |
| `threads.start` | store:2216 | STATE-091..098 |
| `threads.send` | store:2174 | STATE-086..094; `auth_required` opens sign-in card |
| `threads.cancelSend` | store:2164 | STATE-097 |
| `threads.cancelQueued` | store:1693 | STATE-102 |
| `threads.fork` | store:2184 | STATE-099 |
| `threads.interrupt` | store:2241 | STATE-104 |
| `threads.setOption` | store:2259 | STATE-167 |
| `threads.respond` | store:2249 | Toast on error |
| `threads.update` | store:2271, 2527 | Merge summary |
| `threads.acknowledgeFailure` | store:2295 | STATE-138 |
| `threads.attach` | store:2443 | Info toast |
| `threads.detach` | store:2454 | STATE-171 |
| `threads.deletePreview` | comp/DeleteThreadDialog.tsx:22 | Enables confirm; error with retry |
| `threads.delete` | store:2283 | STATE-170 |
| `threads.raw` | comp/RawLogPanel.tsx:61 | Limit 2000; toast |
| `threads.rollback` | store:2344 | STATE-100 |
| `threads.rewindFiles` | store:2421 | STATE-174; result to caller |
| `threads.sideQuestion` | store:2407 | STATE-173 |
| `threads.clearSideAnswers` | store:2391 | Empty the list; toast |
| `search.threads` | comp/CommandPalette.tsx:172 | 120 ms debounce, limit 30, drops stale and excluded hits, error inline |
| `fs.list` | comp/FolderBrowser.tsx:28 | Latest wins; toast |
| `fs.find` | comp/chat/Composer.tsx:369 | 80 ms debounce, limit 30, latest wins, errors → empty |
| `workspace.gitStatus` | store:2307 | STATE-175 |
| `workspace.gitDiff` | comp/drawer/ChangesPanel.tsx:253 | Bounded concurrency, per-file error |
| `workspace.readFile` | comp/drawer/PreviewPanel.tsx:247, comp/chat/Visualization.tsx:29 | Inline error with retry; visualisations use `workspaceOnly` |
| `workspace.worktrees` | store:2326 | STATE-175 |
| `workspace.openExternal` | store:2435 | Toast |
| `settings.get` | store:891, 1217; updates:118; comp/settings/SettingsView.tsx:277; HT | Set `settings`/`deviceSettings` or auto-update flag |
| `settings.update` | store:2762; updates:127; comp/settings/SettingsView.tsx:283; HT | Replace settings; toast |
| `prefs.get` / `prefs.set` | corePrefs:16, 27 | STATE-042..044 |
| `push.status` | comp/settings/SettingsView.tsx:2408, `lib/push.ts:90` | Status or null |
| `push.subscribe` | `lib/push.ts:53` | Re-sent on device ready and language change (remote only) |
| `push.unsubscribe` | `lib/push.ts:83, 95` | When disabled, or subscription no longer valid |
| `remote.status` | comp/settings/SettingsView.tsx:1438, 1495 | Sequence-guarded set; refresh on focus |
| `remote.set` | comp/settings/SettingsView.tsx:1454 | Set status; clear pairing when disabled; inline error |
| `remote.createPairing` | comp/settings/SettingsView.tsx:1470 | Show code, set expiry |
| `remote.revokeDevice` | comp/settings/SettingsView.tsx:1708 | Set status; toast |
| `hosts.list` | store:1215 | `applyHosts` |
| `hosts.add` | comp/settings/SettingsView.tsx:1224, comp/HostSwitcher.tsx:103 | Clear form or reload; list arrives by `hosts.updated` |
| `hosts.rename` | comp/settings/SettingsView.tsx:1324 | Toast on error |
| `hosts.remove` | comp/settings/SettingsView.tsx:1329 | Info toast if not revoked |
| `hosts.check` | shosts:208, comp/settings/SettingsView.tsx:1312 | STATE-157 |
| `voice.status` | store:892, 2724 | Set voice |
| `voice.install` / `voice.uninstall` | store:2737, 2753 | STATE-178 |
| `voice.warmup` | comp/chat/VoiceButton.tsx:287 | At record start if local; errors ignored |
| `voice.transcribe` | comp/chat/VoiceButton.tsx:193 | Segments serialised; stale session ignored |
| `voice.cleanup` | comp/chat/VoiceButton.tsx:141 | Abortable, skip/timeout keeps original, undo offered |
| `storage.status` | store:2580 | STATE-177 |
| `storage.set` | comp/settings/SettingsView.tsx:2665 | `setStorage`; `bad_request` → "unusable folder" |
| `storage.clearDiagnostics` | comp/settings/SettingsView.tsx:2650 | `setStorage`; toast |

Doc mismatch: `docs/API.md` says `hosts.add` and `hosts.rename` return `HostsResult`; `protocol.ts` and `server/hosts.rs:306, 371` use `SavedHost`. Follow the code.

### 2.2 Server events

| Event | Reaction (store:653-761 unless noted) | HostWatch (shosts:92-108) |
|---|---|---|
| `thread.event` | Seq check (STATE-059); then `item_added`/`item_updated` upsert, `text_delta` append, `summary` merge, `options`/`commands`/`usage`/`queue`/`side_answers` replace | ignored |
| `thread.completed` | Unread and alert (STATE-130) | unread and alert |
| `threads.upserted` | `mergeSummaries` | merge, alert |
| `threads.removed` | STATE-069 | forget |
| `agents.updated` | Replace agents | ignored |
| `agents.changed` | Replace or append one | ignored |
| `agents.optionsChanged` | Bump revision | ignored |
| `projects.updated` | Replace projects | ignored |
| `index.progress` | Ignored; nothing in the web app consumes it | ignored |
| `remote.updated` | Set `remote` | ignored |
| `storage.updated` | `setStorage` | ignored |
| `app.navigate` | Open thread or switch host | ignored |
| `hosts.updated` | `applyHosts` | ignored |
| `voice.progress` | Set progress; refresh when done | ignored |
| `update.progress` | `updateProgressed("device")`; host connection feeds `"host"` (store:1106-1108) | ignored |
| `app.resync` | Turned into status `open, reconnected` by ws (STATE-017): reload lists, storage, presence, reopen threads | reload (STATE-151) |

### 2.3 Mock transport (`apps/web/src/mock/MockTransport.ts`)

It emulates per-thread `seq` for opened threads (228-237), `summary` plus `threads.upserted` on changes (256-260), streaming, permissions, collapsed pages (136-141, regardless of size), slow start with `cancelSend` (`?startup=`, 547-562), acknowledge (915-922), offline hosts. It does **not** emulate queue or steering (`send` while running is `busy`, 886-895; `queue` is always `[]`), receipts or `recoverOnly`, resync, reconnects, or replay. Do not use it as the specification for those.

## 3. Web tests to port

### 3.1 In `state/` and `api/` (41 declarations)

`state/threadState.test.ts`
- thread state › `$status with unseen failure $unseenFailureId` (8 cases: 4 statuses × 2)
- thread state › forgets a failure once it has been seen
- thread state › asks for an answer after the turn ended, without counting as busy

`state/draftStorage.test.ts`
- keepRecentDrafts › keeps small drafts in their order
- keepRecentDrafts › drops a draft too large on its own without pushing out the others
- keepRecentDrafts › keeps a long pasted draft that the old 64 KB limit lost
- keepRecentDrafts › prefers the most recent drafts when the total is full
- keepRecentDrafts › keeps at most the newest drafts by count
- keepRecentDrafts › counts UTF-8 bytes, not characters
- stored images › keeps references to uploaded images and counts the others
- stored images › keeps a draft that is only an uploaded image
- stored images › reads drafts saved before images were kept and ignores malformed ones
- joinDrafts › puts a returned message above what was typed since

`state/eventGap.test.ts`
- catches up after missed events while the answer keeps streaming (200 ms open round trip, an event every 30 ms: exactly one reopen per gap)

`state/stopQueue.test.ts`
- returns queued messages to the composer in order when the turn is stopped
- does not return a message the agent already took
- returns a message once when it is cancelled and stopped at the same time
- still stops the turn when a queued message cannot be taken back

`state/toolBodies.test.ts`
- reads a file's many edits without using up the connection's requests

`state/hosts.test.ts`
- watching a host in the background › counts what waits without announcing what was already there
- … › announces questions, failures and completions once
- … › ignores child, archived and unlisted threads
- … › catches up on what finished or asked while the connection was down
- … › stops following a host that was removed

`state/updates.test.ts`
- updates › lets this computer and management pairings update a machine
- updates › offers this computer's update first and a host's only when it can install it
- updates › keeps checking while the app stays open, but not for a paired device
- updates › finishes when the machine comes back as the new version
- updates › asks before stopping running work
- updates › keeps each machine's switch apart

`api/ws.test.ts`
- WsTransport › negotiates gzip compression and preserves frame order across compressed and plain frames
- WsTransport › keeps the socket open when an event listener throws on a compressed frame
- WsTransport › keeps exponential backoff when connections drop shortly after hello and resets once stable
- WsTransport › extends heartbeat on server activity and closes with 4000 only after 8s silence
- WsTransport › probes immediately on online event even right after recent server activity
- WsTransport › notifies open status before flushing queued requests and sets closed before rejecting in-flight calls

`api/HostTransport.test.ts`
- HostTransport › is open only while both connections are, and reports the host's details
- HostTransport › passes on the host's request to reload, but not the serving core's
- HostTransport › keeps this computer's features local and sends the rest to the host
- HostTransport › takes each kind of event from its owner only
- HostTransport › merges settings and changes each part where it belongs

### 3.2 State behaviour tested elsewhere

`lib/notifications.test.ts` (port)
- computeBadgeState › returns zero attention when badge is disabled
- computeBadgeState › uses attention tone for unread completed threads and skips archived or child threads
- computeBadgeState › switches to input tone when any top-level thread awaits input and deduplicates counts
- computeBadgeState › counts only awaiting_input threads when badgeScope is needs_input

`components/drawer/changesStatus.test.tsx` (port the store half)
- says why the Git status could not be read instead of showing no changes
- keeps the last known changes beside the error until a read succeeds

`components/chat/questionProgress.test.ts` (port)
- question progress › survives a reload until the question is settled
- question progress › does not fill a different question that reuses the id
- question progress › keeps only the latest cards

`components/chat/timelineScroll.test.ts` (port if the native timeline loads pages on scroll)
- shouldAutoLoadOlder › does not walk back history when the latest collapsed page fits the viewport
- shouldAutoLoadOlder › does not prefetch older history when scrolling toward the latest page
- shouldAutoLoadOlder › keeps the latest short window stable without new upward intent
- shouldAutoLoadOlder › allows upward navigation even when the page has no scroll range
- shouldAutoLoadOlder › prefetches near the top but not beyond the prefetch distance
- shouldAutoLoadNewer › prefetches toward the latest messages only while the reader heads down
- shouldAutoLoadNewer › fills a history window shorter than the viewport
- shouldPrefillLatest › stops with one spare screen above or when the bounded prefill budget is used

Most store rules in §1 have no web test. The Rust crate needs new tests for at least STATE-019, 048, 049, 061, 076-081, 086-100 and 112-116.

## 4. Core versus client

### 4.1 Where rules live

| Area | Core (authoritative) | Client | Duplicated? |
|---|---|---|---|
| Seq, replay, resync | STATE-190..192 | gap check, reopen | No: two halves of one protocol |
| Receipts, cancel | STATE-194..197 | id choice, recover loop, banner | No |
| Queue, steer | STATE-101, 198 | display, take back into draft | No. Stop clears the queue on both sides; the client takes content back first |
| Status, failure id, open question | STATE-199 | reads fields | No |
| "Needs attention" predicate | `service:1974-1979` | tstate:7-29 | **Yes** |
| Excluded Codex threads | `storage:54-56` (lists, search, lookup) | tstate:31-38 | **Yes**, but broadcasts are not filtered by the core, so the client filter is needed |
| Status transitions worth alerting | `push:100-115, 374-391` | tstate:40-48 | **Yes, and they differ**: push keys failures by id and skips archived; the client compares status only and does not check archived |
| Completion | `thread.completed` once | filters parent/archived/excluded | Filter duplicates push's |
| Unread, badge, drafts, optimistic send, view state | none | client | No |
| Presence | STATE-148, 149 | reports visibility | No |
| Paging, collapsing, find, turns | STATE-202 | window management | No |

### 4.2 Recommendations (conservative)

1. **Do not move client state into the core for this port.** Drafts, outgoing messages, receipts recovery, history windows, unread marks and view state must work while the core is unreachable or is an older remote host.
2. **Put the pure predicates in Rust once** and use them from both the core and the new crate: `is_busy`, `thread_attention`, `has_unseen_failure`, `is_excluded_codex`, `completion_counts`. `verre-proto` is the natural home (orchestrator-owned, so it needs a proposal). Replace the closure at `service:1974-1979` with them. No wire change. React keeps `threadState.ts`.
3. **Keep the two transition functions separate** (`push.rs` and client) until the owner decides which behaviour is right; merging them changes behaviour.
4. **Optional, safe:** filter excluded Codex threads out of `threads.upserted` and `thread.completed` in the core. Clients already drop them. Clients must keep their own filter while older hosts are supported.
5. **Do not try to make React run the Rust reducer** (a WASM build step) now. Keep parity with shared JSON fixtures (event sequences and expected state) run by both vitest and `cargo test`, starting with §3.
6. **Not recommended now because behaviour changes:** server-side unread marks (would catch completions missed while offline), a `threads.get(ids)` method replacing the STATE-049 page scan (would resolve marks the 2000-thread scan leaves open), and a computed `attention` field on `ThreadSummary` (saves a few lines and still needs a client fallback).

## 5. Oddities found while reading (not reproduced)

Decide for each whether the Rust client copies it or fixes it.

1. **Stale open copy.** If a view is released while a forced reopen is in flight, `openThread` sends `threads.close` but leaves the old copy in `open` (store:1858-1862, 1924-1928). Returning to the thread finds it, does not reopen (store:1841), and receives no events until the next reconnect.
2. **A watching client can count as silent.** The client pings only after 25 s without incoming frames (ws:186-193), and the core refreshes presence only on incoming requests (server:613-618). A visible client that only receives a long stream for 75 s can be treated as away (push sent, history refresh paused).
3. **Lost completion.** `thread.completed` is droppable under backpressure (server:375) and is not replayed after reconnect for the shown host, so no unread mark or alert appears. `HostWatch` compensates (STATE-152); the main store does not.
4. **Stale live entries.** STATE-048 step 2 keeps previously live or attention threads that neither the page nor `threads.active` returns after reconnect.
5. **Unreachable branch.** store:756-759 never runs with `WsTransport` (STATE-017).

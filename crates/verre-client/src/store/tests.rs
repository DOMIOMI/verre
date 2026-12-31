//! Ports of the web client's store tests, plus the rules it has no test for.

use std::sync::Arc;

use serde_json::{json, Value};
use verre_proto::{rpc::ServerEvent, ToolContent, ToolStatus};

use super::*;
use crate::transport::{Conn, Frame};

struct Harness {
    store: Store,
    sent: Vec<Request>,
    effects: Vec<Effect>,
}

fn app_info() -> Value {
    json!({
        "version": "1.0.0", "protocolVersion": 1, "platform": "windows", "hostname": "pc",
        "homeDir": "C:/Users/me", "dataDir": "C:/Users/me/.verre", "quickChatDirs": [],
        "remoteClient": false
    })
}

fn summary(id: &str) -> Value {
    json!({
        "id": id, "agentId": "claude", "nativeId": id, "title": id, "preview": null, "cwd": "D:/p",
        "createdAt": 1, "updatedAt": 1, "source": "verre", "origin": null, "status": "idle",
        "live": true, "resumable": true, "parent": null, "childCount": 0, "model": null,
        "archived": false
    })
}

fn user_item(ordinal: u64) -> Value {
    json!({"id": format!("u{ordinal}"), "ordinal": ordinal, "ts": 1, "turnId": "t",
        "type": "user_message", "content": [{"type": "text", "text": "hi"}]})
}

fn agent_item(ordinal: u64, text: &str) -> Value {
    json!({"id": format!("a{ordinal}"), "ordinal": ordinal, "ts": 1, "turnId": "t",
        "type": "agent_message", "text": text, "streaming": true})
}

fn snapshot(id: &str, seq: u64, items: Vec<Value>) -> Value {
    json!({
        "thread": summary(id), "items": items, "hasMore": false, "seq": seq, "options": [],
        "commands": [], "usage": {"lastTurn": null, "total": null, "rateLimits": []},
        "queue": [], "sideAnswers": []
    })
}

impl Harness {
    fn new() -> Self {
        Self::with(Init {
            visible: true,
            now: 1_000,
            ..Init::default()
        })
    }

    fn with(init: Init) -> Self {
        let mut harness = Harness {
            store: Store::new(init),
            sent: Vec::new(),
            effects: Vec::new(),
        };
        let info = serde_json::from_value(app_info()).unwrap();
        harness.store.handle(
            Conn::Device,
            Frame::Open {
                info: Some(Box::new(info)),
                reconnected: false,
            },
        );
        harness.drain();
        harness.answer_lists(vec![]);
        harness
    }

    fn answer_lists(&mut self, threads: Vec<Value>) {
        self.answer_all("agents.list", json!({"agents": []}));
        self.answer_all("projects.list", json!({"projects": []}));
        self.answer_all("settings.get", settings());
        self.answer_all("hosts.list", json!({"hosts": []}));
        self.answer_all("prefs.get", json!({"prefs": {}}));
        self.answer_all(
            "threads.list",
            json!({"threads": threads, "nextCursor": null}),
        );
        self.answer_all("threads.active", json!({"threads": []}));
    }

    fn drain(&mut self) {
        let (sent, effects) = self.store.take();
        self.sent.extend(sent);
        self.effects.extend(effects);
    }

    fn pending(&self, method: &str) -> usize {
        self.sent.iter().filter(|r| r.method == method).count()
    }

    fn next(&mut self, method: &str) -> Request {
        self.drain();
        let at = self
            .sent
            .iter()
            .position(|r| r.method == method)
            .unwrap_or_else(|| panic!("no {method} in {:?}", self.methods()));
        self.sent.remove(at)
    }

    fn methods(&self) -> Vec<&'static str> {
        self.sent.iter().map(|r| r.method).collect()
    }

    fn reply(&mut self, request: &Request, result: Value) {
        self.store.handle(
            request.conn,
            Frame::Response(verre_proto::rpc::RpcResponse {
                id: request.id,
                result: Some(result),
                error: None,
            }),
        );
        self.drain();
    }

    fn fail(&mut self, request: &Request, code: &str) {
        self.store.handle(
            request.conn,
            Frame::Response(
                serde_json::from_value(
                    json!({"id": request.id, "error": {"code": code, "message": code}}),
                )
                .unwrap(),
            ),
        );
        self.drain();
    }

    fn fail_saying(&mut self, request: &Request, code: &str, message: &str) {
        self.store.handle(
            request.conn,
            Frame::Response(
                serde_json::from_value(
                    json!({"id": request.id, "error": {"code": code, "message": message}}),
                )
                .unwrap(),
            ),
        );
        self.drain();
    }
    fn answer(&mut self, method: &str, result: Value) {
        let request = self.next(method);
        self.reply(&request, result);
    }

    fn answer_all(&mut self, method: &str, result: Value) {
        self.drain();
        while self.sent.iter().any(|r| r.method == method) {
            self.answer(method, result.clone());
        }
    }

    fn event(&mut self, event: Value) {
        let event: ServerEvent = serde_json::from_value(event).unwrap();
        self.store
            .handle(Conn::Device, Frame::Event(Arc::new(event)));
        self.drain();
    }

    fn open_thread(&mut self, id: &str, seq: u64, items: Vec<Value>) {
        self.store.navigate(Route::Thread(id.into()), false);
        self.store.retain(id);
        self.answer("threads.open", snapshot(id, seq, items));
    }

    fn type_draft(&mut self, key: &str, text: &str) {
        self.store
            .update_draft(key, |draft| draft.text = text.into());
        self.drain();
    }

    fn text(&self, id: &str, item: &str) -> String {
        match &self.store.open[id]
            .items
            .iter()
            .find(|i| i.id == item)
            .unwrap()
            .kind
        {
            ItemKind::AgentMessage { text, .. } => text.clone(),
            other => panic!("{other:?}"),
        }
    }

    fn last_recovery(&self) -> Value {
        self.effects
            .iter()
            .rev()
            .find_map(|effect| match effect {
                Effect::WriteRecovery(value) => Some(value.clone()),
                _ => None,
            })
            .expect("a recovery write")
    }
}

fn settings() -> Value {
    serde_json::to_value(Settings::default()).unwrap()
}

fn delta(seq: u64, text: &str) -> Value {
    json!({"event": "thread.event", "data": {"threadId": "t", "seq": seq,
        "event": {"type": "text_delta", "itemId": "a2", "delta": text}}})
}

#[test]
fn catches_up_after_missed_events_while_the_answer_keeps_streaming() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![user_item(1), agent_item(2, "")]);
    h.event(delta(2, "a"));
    h.event(delta(4, "c"));
    h.event(delta(5, "d"));
    h.event(delta(6, "e"));
    assert_eq!(h.text("t", "a2"), "a");
    assert_eq!(h.pending("threads.open"), 1, "one reopen per gap");
    h.answer(
        "threads.open",
        snapshot("t", 6, vec![agent_item(2, "abcde")]),
    );
    h.event(delta(7, "f"));
    assert_eq!(h.text("t", "a2"), "abcdef");
    h.event(delta(7, "f"));
    assert_eq!(h.text("t", "a2"), "abcdef");
}

#[test]
fn an_open_result_applies_before_the_events_that_follow_it() {
    let mut h = Harness::new();
    h.store.retain("t");
    let open = h.next("threads.open");
    h.event(delta(2, "lost"));
    h.reply(&open, snapshot("t", 1, vec![agent_item(2, "x")]));
    h.event(delta(2, "y"));
    assert_eq!(h.text("t", "a2"), "xy");
    assert_eq!(h.pending("threads.open"), 0);
}

#[test]
fn a_view_left_while_loading_closes_the_thread_once_it_lands() {
    let mut h = Harness::new();
    h.store.retain("t");
    h.drain();
    h.store.release("t");
    let open = h.next("threads.open");
    h.reply(&open, snapshot("t", 1, vec![]));
    assert!(!h.store.open.contains_key("t"));
    assert_eq!(h.pending("threads.close"), 1);
}

#[test]
fn releasing_a_view_and_taking_it_again_keeps_the_thread() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![]);
    h.store.release("t");
    h.store.retain("t");
    h.drain();
    assert!(h.store.open.contains_key("t"));
    assert_eq!(h.pending("threads.close"), 0);
    h.store.release("t");
    h.drain();
    assert!(!h.store.open.contains_key("t"));
    assert_eq!(h.pending("threads.close"), 1);
}

#[test]
fn a_sent_message_waits_for_the_thread_to_show_it() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![user_item(1)]);
    h.type_draft("t", "hello");
    h.store.send_draft("t", SendKind::Thread);
    let send = h.next("threads.send");
    assert_eq!(
        send.params["content"],
        json!([{"type": "text", "text": "hello"}])
    );
    assert!(send.params["clientMessageId"].is_string());
    assert_eq!(h.store.outgoing["t"].after, Some(1));
    assert!(h.store.shown_outgoing("t").is_some());
    h.reply(&send, json!({}));
    assert_eq!(h.store.outgoing["t"].stage, Stage::Delivered);
    assert!(!h.store.is_sending("t"));
    h.event(
        json!({"event": "thread.event", "data": {"threadId": "t", "seq": 2,
        "event": {"type": "item_added", "item": user_item(3)}}}),
    );
    assert!(h.store.shown_outgoing("t").is_none());
    h.store.set_now(10_000);
    assert!(h.store.outgoing.is_empty());
}

#[test]
fn a_failed_send_returns_above_what_was_typed_since() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![]);
    h.type_draft("t", "first");
    h.store.send_draft("t", SendKind::Thread);
    let send = h.next("threads.send");
    h.type_draft("t", "second");
    h.fail(&send, "busy");
    assert_eq!(h.store.drafts["t"].text, "first\n\nsecond");
    assert!(h.store.outgoing.is_empty());
    assert_eq!(h.store.toasts.len(), 1);
}

#[test]
fn a_lost_connection_asks_for_the_receipt_and_reports_unknown_delivery() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![]);
    h.type_draft("t", "hello");
    h.store.send_draft("t", SendKind::Thread);
    let send = h.next("threads.send");
    let attempt = send.params["clientMessageId"].clone();
    h.store.handle(
        Conn::Device,
        Frame::Closed {
            lost: vec![send.id],
        },
    );
    let retry = h.next("threads.send");
    assert_eq!(retry.params["clientMessageId"], attempt);
    assert_eq!(retry.params["recoverOnly"], true);
    h.fail(&retry, "delivery_unknown");
    assert!(h.store.unconfirmed_drafts.contains("t"));
    assert_eq!(h.store.drafts["t"].text, "hello");
    // Sending the unchanged draft again asks for the same receipt.
    h.store.send_draft("t", SendKind::Thread);
    assert_eq!(h.next("threads.send").params["clientMessageId"], attempt);
}

#[test]
fn editing_or_resending_anyway_takes_a_new_id() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![]);
    h.type_draft("t", "hello");
    h.store.send_draft("t", SendKind::Thread);
    let send = h.next("threads.send");
    let attempt = send.params["clientMessageId"].clone();
    h.fail(&send, "delivery_unknown");
    h.store.confirm_verbatim_resend("t");
    h.store.send_draft("t", SendKind::Thread);
    let again = h.next("threads.send");
    assert_ne!(again.params["clientMessageId"], attempt);
    assert!(again.params.get("recoverOnly").is_none());
}

#[test]
fn a_message_taken_back_is_restored_without_an_error() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![]);
    h.type_draft("t", "hello");
    h.store.send_draft("t", SendKind::Thread);
    let send = h.next("threads.send");
    h.store.cancel_send("t");
    h.answer("threads.cancelSend", json!({"cancelled": true}));
    h.fail(&send, "cancelled");
    assert_eq!(h.store.drafts["t"].text, "hello");
    assert!(h.store.toasts.is_empty());
}

#[test]
fn a_new_thread_moves_the_message_to_it() {
    let mut h = Harness::new();
    let key = compose::new_draft_key(Some("D:/p"));
    h.store.navigate(
        Route::New {
            project: Some("D:/p".into()),
            agent: None,
        },
        false,
    );
    h.type_draft(&key, "start");
    h.store.send_draft(
        &key,
        SendKind::Start {
            agent_id: "claude".into(),
            cwd: "D:/p".into(),
            options: Default::default(),
        },
    );
    let start = h.next("threads.start");
    assert_eq!(start.params["agentId"], "claude");
    h.reply(&start, json!({"thread": summary("n")}));
    assert_eq!(h.store.route, Route::Thread("n".into()));
    assert_eq!(h.store.outgoing["n"].after, Some(-1));
    assert!(h.store.threads.contains_key("n"));
}

fn queue_of(entries: &[(&str, &str)]) -> Value {
    let messages: Vec<Value> = entries
        .iter()
        .map(|(id, text)| json!({"id": id, "content": [{"type": "text", "text": text}]}))
        .collect();
    json!({"event": "thread.event", "data": {"threadId": "t", "seq": 2,
        "event": {"type": "queue", "messages": messages}}})
}

fn cancelled(id: &str, text: &str) -> Value {
    json!({"cancelled": {"id": id, "content": [{"type": "text", "text": text}]}})
}

#[test]
fn stopping_returns_queued_messages_to_the_composer_in_order() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![]);
    h.event(queue_of(&[("1", "one"), ("2", "two")]));
    h.type_draft("t", "typed");
    h.store.interrupt("t");
    h.drain();
    assert_eq!(h.pending("threads.interrupt"), 0);
    h.answer("threads.cancelQueued", cancelled("1", "one"));
    h.answer("threads.cancelQueued", cancelled("2", "two"));
    assert_eq!(h.store.drafts["t"].text, "one\n\ntwo\n\ntyped");
    assert_eq!(h.pending("threads.interrupt"), 1);
}

#[test]
fn a_message_the_agent_already_took_does_not_return_and_stop_still_happens() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![]);
    h.event(queue_of(&[("1", "one"), ("2", "two")]));
    h.store.interrupt("t");
    h.answer("threads.cancelQueued", json!({"cancelled": null}));
    let second = h.next("threads.cancelQueued");
    h.fail(&second, "internal");
    assert!(!h.store.drafts.contains_key("t"));
    assert_eq!(h.pending("threads.interrupt"), 1);
}

#[test]
fn a_message_cancelled_and_stopped_at_once_returns_once() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![]);
    h.event(queue_of(&[("1", "one")]));
    h.store.cancel_queued("t", "1");
    h.store.interrupt("t");
    h.drain();
    assert_eq!(h.pending("threads.cancelQueued"), 1);
    h.answer("threads.cancelQueued", cancelled("1", "one"));
    assert_eq!(h.store.drafts["t"].text, "one");
    assert_eq!(h.pending("threads.interrupt"), 1);
}

#[test]
fn reads_many_tool_bodies_a_few_at_a_time() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![]);
    let ids: Vec<String> = (0..20).map(|n| format!("c{n}")).collect();
    h.store.load_tool_bodies("t", &ids);
    h.store.load_tool_bodies("t", &ids);
    h.drain();
    assert_eq!(h.pending("threads.item"), 4);
}

fn tool_item(id: &str, status: &str, content: Value) -> Value {
    json!({"id": id, "ordinal": 1, "ts": 1, "turnId": "t", "type": "tool_call", "callId": id,
        "kind": "edit", "name": null, "title": "Task", "status": status, "input": null,
        "output": null, "content": content, "locations": [], "childThreadIds": []})
}

fn updated(seq: u64, item: Value) -> Value {
    json!({"event": "thread.event", "data": {"threadId": "t", "seq": seq,
        "event": {"type": "item_updated", "item": item}}})
}

#[test]
fn an_open_call_keeps_its_body_until_the_newer_one_is_read() {
    let mut h = Harness::new();
    let summary = |added: u32| {
        json!([{"type": "omitted", "files": [{"path": "a", "additions": added, "deletions": 0}],
            "exitCode": null, "subagent": false}])
    };
    let text = |text: &str| json!([{"type": "text", "text": text}]);
    let shown = |h: &Harness| {
        let ItemKind::ToolCall(call) = &h.store.open["t"].items[0].kind else {
            panic!("a call");
        };
        let body = crate::timeline::body(call)
            .iter()
            .map(|block| match block {
                ToolContent::Text { text } => text.clone(),
                other => format!("{other:?}"),
            })
            .collect::<String>();
        (crate::timeline::omitted(call), body, call.status)
    };
    let running = ToolStatus::InProgress;
    h.open_thread("t", 1, vec![tool_item("c", "in_progress", summary(1))]);
    assert_eq!(shown(&h), (true, String::new(), running));

    h.store.load_tool_body("t", "c");
    let read = h.next("threads.item");
    h.event(updated(2, tool_item("c", "in_progress", summary(2))));
    h.store.load_tool_body("t", "c");
    h.drain();
    assert_eq!(h.pending("threads.item"), 0, "one read at a time");
    h.reply(
        &read,
        json!({"item": tool_item("c", "in_progress", text("one"))}),
    );
    assert_eq!(shown(&h), (true, "one".into(), running));

    h.store.load_tool_body("t", "c");
    h.answer(
        "threads.item",
        json!({"item": tool_item("c", "in_progress", text("two"))}),
    );
    assert_eq!(shown(&h), (false, "two".into(), running));

    // A read that failed is tried again once the call changes.
    h.event(updated(3, tool_item("c", "in_progress", summary(3))));
    h.store.load_tool_body("t", "c");
    let read = h.next("threads.item");
    h.fail(&read, "internal");
    assert!(h.store.tool_body_error("t", "c").is_some());
    h.event(updated(4, tool_item("c", "completed", summary(4))));
    assert!(h.store.tool_body_error("t", "c").is_none());
    assert_eq!(
        shown(&h),
        (true, "two".into(), ToolStatus::Completed),
        "the row says it ended, with the last body"
    );
    let ItemKind::ToolCall(call) = &h.store.open["t"].items[0].kind else {
        panic!("a call");
    };
    assert_eq!(crate::timeline::diff_stats(&call.content), (4, 0));

    // A thread opened again after the connection dropped keeps the body too. A read that failed
    // then waits for the user, so one too large for the link does not break it again and again.
    h.store.load_tool_body("t", "c");
    let read = h.next("threads.item");
    h.fail(&read, "internal");
    h.store.open_thread("t", true);
    h.answer(
        "threads.open",
        snapshot("t", 9, vec![tool_item("c", "completed", summary(4))]),
    );
    assert_eq!(shown(&h).1, "two");
    assert!(h.store.tool_body_error("t", "c").is_some());
}

#[test]
fn older_pages_past_the_limit_open_a_window_that_joins_back() {
    let mut h = Harness::new();
    let tail: Vec<Value> = (3_900..4_100).map(user_item).collect();
    let mut open = snapshot("t", 1, tail);
    open["hasMore"] = true.into();
    h.store.retain("t");
    h.answer("threads.open", open);
    for page in (0..8).rev() {
        h.store.load_older(
            "t",
            || true,
            false,
            |_, paged| assert_eq!(paged, open::Paged::Loaded),
        );
        let items: Vec<Value> = (page * 500..page * 500 + 500)
            .filter(|n| *n < 3_900)
            .map(user_item)
            .collect();
        h.answer(
            "threads.items",
            json!({"items": items, "hasMore": page > 0}),
        );
    }
    let thread = &h.store.open["t"];
    let history = thread.history.as_ref().expect("a detached window");
    assert_eq!(history.items.len(), 3_500);
    assert_eq!(history.items[0].ordinal, 0);
    assert!(thread.has_more);
    h.store.load_newer("t", |_, _| {});
    let between: Vec<Value> = (3_500..3_900).map(user_item).collect();
    h.answer("threads.items", json!({"items": between, "hasMore": false}));
    let thread = &h.store.open["t"];
    assert!(thread.history.is_none());
    assert_eq!(thread.items.len(), 4_100);
    assert!(thread
        .items
        .windows(2)
        .all(|w| w[0].ordinal + 1 == w[1].ordinal));
    // Views learn of it: going back to the latest replaces the rows they drew.
    let before = h.store.revision;
    h.store.follow_latest("t");
    assert!(h.store.revision > before);
}

#[test]
fn a_load_keeps_live_threads_and_prefers_newer_summaries() {
    let mut h = Harness::new();
    let mut live = summary("live");
    live["live"] = true.into();
    h.store.load_threads(None);
    let mut newer = summary("x");
    newer["title"] = "newer".into();
    h.event(json!({"event": "threads.upserted", "data": {"threads": [live, newer]}}));
    h.answer(
        "threads.list",
        json!({"threads": [summary("x")], "nextCursor": "c"}),
    );
    h.answer("threads.active", json!({"threads": []}));
    assert_eq!(h.store.threads["x"].title, "newer");
    assert!(h.store.threads.contains_key("live"));
    assert_eq!(h.store.threads_cursor.as_deref(), Some("c"));
}

#[test]
fn an_unread_mark_is_dropped_only_once_the_thread_is_known_gone() {
    let mut h = Harness::new();
    h.store.mark_unread("old");
    h.store.load_threads(None);
    h.answer("threads.list", json!({"threads": [], "nextCursor": "more"}));
    h.answer("threads.active", json!({"threads": []}));
    h.answer("threads.list", json!({"threads": [], "nextCursor": "c2"}));
    h.answer("threads.list", json!({"threads": [], "nextCursor": "c3"}));
    h.answer("threads.list", json!({"threads": [], "nextCursor": "c4"}));
    h.answer("threads.list", json!({"threads": [], "nextCursor": "c5"}));
    assert!(h.store.unread.contains_key("old"), "the scan is incomplete");
    h.store.load_threads(None);
    h.answer("threads.list", json!({"threads": [], "nextCursor": "more"}));
    h.answer("threads.active", json!({"threads": []}));
    h.answer("threads.list", json!({"threads": [], "nextCursor": null}));
    assert!(!h.store.unread.contains_key("old"));
}

#[test]
fn a_finished_thread_elsewhere_is_marked_unread_and_alerts() {
    let mut h = Harness::new();
    h.event(json!({"event": "threads.upserted", "data": {"threads": [summary("t")]}}));
    h.event(json!({"event": "thread.completed", "data": {"thread": summary("t")}}));
    assert!(h.store.unread.contains_key("t"));
    assert_eq!(h.pending("app.notify"), 1);
    assert!(h
        .effects
        .iter()
        .any(|e| matches!(e, Effect::Badge(b) if b.count == 1)));
    h.store.navigate(Route::Thread("t".into()), false);
    assert!(!h.store.unread.contains_key("t"));
}

#[test]
fn drafts_and_the_open_thread_survive_a_restart() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![]);
    h.type_draft("t", "unsent");
    h.store.set_now(2_000);
    h.drain();
    let recovery = h.last_recovery();
    assert_eq!(recovery["threadId"], "t");
    assert_eq!(recovery["drafts"]["t"]["text"], "unsent");

    let restored = Harness::with(Init {
        recovery: Some(recovery),
        visible: true,
        ..Init::default()
    });
    assert_eq!(restored.store.route, Route::Thread("t".into()));
    assert_eq!(restored.store.drafts["t"].text, "unsent");
}

#[test]
fn a_message_on_its_way_is_kept_with_its_receipt() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![]);
    h.type_draft("t", "in flight");
    h.store.send_draft("t", SendKind::Thread);
    let send = h.next("threads.send");
    let recovery = h.last_recovery();
    let stored = &recovery["drafts"]["t"];
    assert_eq!(stored["text"], "in flight");
    assert_eq!(stored["pending"]["id"], send.params["clientMessageId"]);

    let mut restored = Harness::with(Init {
        recovery: Some(recovery),
        visible: true,
        ..Init::default()
    });
    restored.store.send_draft("t", SendKind::Thread);
    let retry = restored.next("threads.send");
    assert_eq!(
        retry.params["clientMessageId"],
        send.params["clientMessageId"]
    );
    assert_eq!(retry.params["recoverOnly"], true);
}

#[test]
fn a_hidden_launch_waits_to_reopen_the_last_thread() {
    let mut h = Harness::with(Init {
        recovery: Some(json!({"threadId": "t", "drafts": {}})),
        visible: false,
        ..Init::default()
    });
    assert_eq!(h.store.route, Route::Empty);
    h.store.set_visible(true);
    assert_eq!(h.store.route, Route::Thread("t".into()));
}

#[test]
fn images_upload_before_the_message_goes_and_are_released_when_unused() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![]);
    let ids = h.store.attach_images(
        "t",
        vec![(
            "image/png".into(),
            3,
            AttachmentSource::Bytes(vec![1, 2, 3].into()),
        )],
    );
    h.drain();
    assert!(h.effects.iter().any(|e| matches!(e, Effect::Upload { .. })));
    h.store.send_draft("t", SendKind::Thread);
    h.drain();
    assert_eq!(h.pending("threads.send"), 0);
    h.store.uploaded(
        ids[0],
        Ok(compose::Uploaded {
            reference: "r1".into(),
            mime_type: "image/png".into(),
            size: 3,
        }),
    );
    let send = h.next("threads.send");
    assert_eq!(
        send.params["content"],
        json!([{"type": "image", "mimeType": "image/png", "data": null, "uri": "verre-attachment:r1"}])
    );
    h.reply(&send, json!({}));
    h.store.set_now(100_000);
    h.drain();
    assert!(h.effects.contains(&Effect::RemoveAttachment("r1".into())));
}

#[test]
fn preferences_win_over_the_core_until_stored() {
    let mut h = Harness::with(Init {
        visible: true,
        ..Init::default()
    });
    h.store.save_pref("theme", "dark".into(), false);
    h.store.set_now(2_000);
    let set = h.next("prefs.set");
    assert_eq!(set.params["prefs"]["theme"], "dark");
}

fn update_check(available: bool) -> Value {
    json!({
        "currentVersion": "1.0.0", "latestVersion": "1.1.0", "available": available,
        "canAutoInstall": false, "releaseUrl": null, "notes": null, "publishedAt": null
    })
}

#[test]
fn updates_are_checked_on_a_schedule_and_announced_once() {
    let mut h = Harness::new();
    assert_eq!(h.pending("app.checkUpdate"), 0);
    h.store.set_now(1_000 + 4_500);
    h.answer("app.checkUpdate", update_check(true));
    assert_eq!(h.store.updates.new_version(), Some("1.1.0"));
    assert_eq!(h.store.toasts.len(), 1);
    // Six hours on the first toast is gone, and the same version does not bring another.
    h.store.set_now(5_500 + 6 * 3_600_000);
    h.answer("app.checkUpdate", update_check(true));
    assert!(h.store.toasts.is_empty());
}

#[test]
fn a_failed_scheduled_check_is_quiet_and_retried_sooner() {
    let mut h = Harness::new();
    h.store.set_now(1_000 + 4_500);
    let request = h.next("app.checkUpdate");
    h.fail(&request, "agent_unavailable");
    assert!(h.store.toasts.is_empty());
    h.store.set_now(5_500 + 30 * 60_000);
    h.answer("app.checkUpdate", update_check(false));
    h.store.check_update(Machine::Device);
    let request = h.next("app.checkUpdate");
    h.fail(&request, "agent_unavailable");
    assert_eq!(h.store.toasts.len(), 1, "an asked-for check says why");
}

#[test]
fn installing_over_running_work_asks_first() {
    let mut h = Harness::new();
    h.store.install_update(Machine::Device, false);
    let request = h.next("app.installUpdate");
    assert_eq!(request.params, json!({}));
    h.fail(&request, "background_work");
    assert!(h.store.updates.confirm && !h.store.updates.installing);
    assert!(h.store.toasts.is_empty());
    h.store.install_update(Machine::Device, true);
    assert!(!h.store.updates.confirm);
    let request = h.next("app.installUpdate");
    assert_eq!(request.params, json!({"force": true}));
    h.reply(
        &request,
        json!({"restarting": true, "openedExternal": false}),
    );
    assert!(h.store.updates.installing);
    h.event(json!({"event": "update.progress", "data": {
        "stage": "error", "downloadedBytes": 1, "totalBytes": 2, "done": true,
        "error": "broke"}}));
    assert!(!h.store.updates.installing);
    assert_eq!(h.store.toasts.len(), 1);
}

#[test]
fn a_failed_storage_read_is_kept_for_the_page() {
    let mut h = Harness::new();
    h.store.refresh_storage();
    let request = h.next("storage.status");
    h.fail(&request, "internal");
    assert_eq!(h.store.storage_error.as_deref(), Some("internal"));
    h.store.refresh_storage();
    assert_eq!(h.store.storage_error, None);
}

#[test]
fn keeps_why_a_thread_did_not_open_until_it_is_tried_again() {
    let mut h = Harness::new();
    h.store.retain("t1");
    let open = h.next("threads.open");
    h.fail(&open, "not_found");
    let error = h.store.open_errors.get("t1").expect("the failure is kept");
    assert!(!error.needs_sign_in());
    assert_eq!(error.message, "not_found");
    h.store.open_thread("t1", false);
    assert!(h.store.open_errors.is_empty());
    let open = h.next("threads.open");
    h.fail(&open, "auth_required");
    assert!(h.store.open_errors["t1"].needs_sign_in());
}

#[test]
fn a_send_refused_for_sign_in_is_remembered_for_its_thread() {
    let mut h = Harness::new();
    h.store.retain("t1");
    let open = h.next("threads.open");
    h.reply(&open, snapshot("t1", 1, vec![]));
    h.store.update_draft("t1", |draft| draft.text = "hi".into());
    h.store.send_draft("t1", SendKind::Thread);
    let send = h.next("threads.send");
    h.fail(&send, "auth_required");
    assert!(h.store.sign_in_required.contains("t1"));
    assert_eq!(h.store.draft("t1").map(|d| d.text.as_str()), Some("hi"));
}

#[test]
fn history_is_edited_only_while_the_thread_is_at_rest_and_its_agent_is_usable() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![user_item(1)]);
    assert!(h.store.history_capabilities("t").is_none(), "no agent yet");
    h.store.agents = vec![serde_json::from_value(json!({
        "id": "claude", "name": "Claude", "kind": "acp", "installed": true,
        "path": null, "version": null, "error": null,
        "auth": {"state": "unknown", "methods": [], "account": null},
        "capabilities": {"imageInput": false, "midTurnInput": false, "resume": true,
            "listSessions": false,
            "historyEdit": {"rollbackConversation": true, "rewindFiles": false,
                "previewRewindFiles": false}},
    }))
    .unwrap()];
    let rolls_back = |h: &Harness| {
        h.store
            .history_capabilities("t")
            .is_some_and(|c| c.history_edit.rollback_conversation)
    };
    assert!(rolls_back(&h));
    let set = |h: &mut Harness, status: &str| {
        let mut changed = summary("t");
        changed["status"] = json!(status);
        h.event(json!({"event": "threads.upserted", "data": {"threads": [changed]}}));
    };
    set(&mut h, "running");
    assert!(!rolls_back(&h), "a running thread");
    set(&mut h, "idle");
    assert!(rolls_back(&h));
    let settings = h.store.settings.as_mut().unwrap();
    let agent = settings.agents.entry("claude".into()).or_default();
    agent.enabled = false;
    assert!(!rolls_back(&h), "a disabled agent");
}

#[test]
fn turning_off_every_installed_agent_says_so() {
    let mut h = Harness::new();
    let agent = |id: &str, installed: bool| {
        serde_json::from_value::<verre_proto::AgentInfo>(json!({
            "id": id, "name": id, "kind": "acp", "installed": installed,
            "path": null, "version": null, "error": null,
            "auth": {"state": "unknown", "methods": [], "account": null},
            "capabilities": {"imageInput": false, "midTurnInput": false, "resume": true,
                "listSessions": false},
        }))
        .unwrap()
    };
    h.store.agents = vec![agent("claude", true), agent("goose", false)];
    h.store.agents_loading = false;
    assert!(!h.store.no_agents_enabled());
    let settings = h.store.settings.as_mut().unwrap();
    settings.agents.entry("claude".into()).or_default().enabled = false;
    assert!(h.store.no_agents_enabled(), "a missing preset left on");
    h.store.agents.remove(0);
    assert!(!h.store.no_agents_enabled(), "nothing installed");
}

const HOST: &str = "0123456789abcdef";

fn host_list() -> Value {
    json!({"hosts": [{"id": HOST, "name": "Server", "address": "https://server.example"}]})
}

impl Harness {
    fn on(conn: Conn, harness: &mut Harness, event: Value) {
        let event: ServerEvent = serde_json::from_value(event).unwrap();
        harness.store.handle(conn, Frame::Event(Arc::new(event)));
        harness.drain();
    }

    /// Opens a connection to a core and hands back the request for `method` sent over it.
    fn open_conn(&mut self, conn: Conn) {
        let info = serde_json::from_value(app_info()).unwrap();
        let open = Frame::Open {
            info: Some(Box::new(info)),
            reconnected: false,
        };
        self.store.handle(conn, open);
        self.drain();
    }

    fn answer_on(&mut self, conn: Conn, method: &str, result: Value) -> Value {
        self.drain();
        let at = self
            .sent
            .iter()
            .position(|r| r.method == method && r.conn == conn)
            .unwrap_or_else(|| panic!("no {method} on {conn:?} in {:?}", self.sent));
        let request = self.sent.remove(at);
        self.reply(&request, result);
        request.params
    }
}

#[test]
fn a_shown_host_gets_its_requests_and_each_core_keeps_its_own_preferences() {
    let mut harness = Harness {
        store: Store::new(Init {
            host: Some(HOST.into()),
            visible: true,
            now: 1_000,
            ..Init::default()
        }),
        sent: Vec::new(),
        effects: Vec::new(),
    };
    harness.open_conn(Conn::Device);
    harness.open_conn(Conn::Host);
    harness.answer_on(Conn::Device, "hosts.list", host_list());
    let device = json!({"prefs": {"theme": "light", "filters": {"agents": ["mine"]}}});
    let host = json!({"prefs": {"theme": "dark", "lastAgent": "codex"}});
    let watched = harness
        .sent
        .iter()
        .position(|r| r.method == "prefs.get" && r.conn == Conn::Device)
        .unwrap();
    let watched = harness.sent.remove(watched);
    harness.reply(&watched, device.clone());
    harness.answer_on(Conn::Device, "prefs.get", device);
    harness.answer_on(Conn::Host, "prefs.get", host);
    assert!(harness
        .sent
        .iter()
        .any(|r| r.method == "agents.list" && r.conn == Conn::Host));
    assert!(harness
        .sent
        .iter()
        .any(|r| r.method == "hosts.list" || r.method == "settings.get"));
    assert!(harness
        .sent
        .iter()
        .all(|r| r.method != "agents.list" || r.conn == Conn::Host));

    harness.sent.retain(|r| r.method != "prefs.set");
    harness.store.save_pref("theme", json!("system"), true);
    let sent = harness.answer_on(Conn::Device, "prefs.set", json!({}));
    assert_eq!(sent["prefs"]["theme"], "system");
    assert_eq!(sent["prefs"]["filters"]["agents"][0], "mine");

    harness.store.save_pref("lastAgent", json!("claude"), true);
    let sent = harness.answer_on(Conn::Host, "prefs.set", json!({}));
    assert_eq!(sent["prefs"]["lastAgent"], "claude");
    assert_eq!(sent["prefs"]["theme"], "dark");
}

#[test]
fn another_host_is_watched_for_what_waits_there() {
    let mut harness = Harness::new();
    harness.effects.clear();
    Harness::on(
        Conn::Device,
        &mut harness,
        json!({"event": "hosts.updated", "data": host_list()}),
    );
    let key = crate::transport::HostKey::parse(HOST).unwrap();
    let conn = Conn::Watch(key);
    assert!(harness.effects.contains(&Effect::ConnectHost(key)));

    harness.open_conn(conn);
    let presence = harness.answer_on(conn, "app.presence", json!({}));
    assert_eq!(presence["visible"], false);
    harness.answer_on(conn, "prefs.get", json!({"prefs": {"theme": "dark"}}));
    let mut running = summary("r");
    running["status"] = "running".into();
    harness.answer_on(conn, "threads.active", json!({"threads": [running]}));
    assert_eq!(harness.store.host_activity(HOST), (0, 0));
    assert!(harness.sent.iter().all(|r| r.method != "app.notify"));

    let mut asking = summary("r");
    asking["status"] = "awaiting_input".into();
    Harness::on(
        conn,
        &mut harness,
        json!({"event": "threads.upserted", "data": {"threads": [asking]}}),
    );
    assert_eq!(harness.store.host_activity(HOST), (1, 0));
    assert_eq!(harness.store.waiting_elsewhere(), (1, true));
    let alert = harness.next("app.notify");
    assert_eq!(alert.conn, Conn::Device);
    assert_eq!(alert.params["hostId"], HOST);
    assert!(alert.params["body"].as_str().unwrap().ends_with("· Server"));

    Harness::on(
        conn,
        &mut harness,
        json!({"event": "thread.completed", "data": {"thread": summary("done")}}),
    );
    assert_eq!(harness.store.host_activity(HOST), (1, 1));
    let saved = harness.answer_on(conn, "prefs.set", json!({}));
    assert_eq!(saved["prefs"]["unreadCompleted"]["done"], true);
    assert_eq!(saved["prefs"]["theme"], "dark");

    harness.effects.clear();
    Harness::on(
        Conn::Device,
        &mut harness,
        json!({"event": "hosts.updated", "data": {"hosts": []}}),
    );
    assert!(harness.effects.contains(&Effect::DisconnectHost(key)));
    assert_eq!(harness.store.waiting_elsewhere(), (0, false));
}

#[test]
fn an_unanswering_shown_host_is_asked_about_at_most_every_five_seconds() {
    let mut harness = Harness {
        store: Store::new(Init {
            host: Some(HOST.into()),
            now: 1_000,
            ..Init::default()
        }),
        sent: Vec::new(),
        effects: Vec::new(),
    };
    harness.open_conn(Conn::Device);
    let checks = |harness: &mut Harness| {
        harness
            .store
            .handle(Conn::Host, Frame::Closed { lost: vec![] });
        harness.drain();
        harness.pending("hosts.check")
    };
    assert_eq!(checks(&mut harness), 1);
    assert_eq!(checks(&mut harness), 1);
    harness.store.set_now(7_000);
    assert_eq!(checks(&mut harness), 2);
    harness.answer_on(Conn::Device, "hosts.check", json!({"state": "unpaired"}));
    assert!(harness.store.host_check().is_some());
    harness.open_conn(Conn::Host);
    assert!(harness.store.host_check().is_none());
}

#[test]
fn a_clicked_notification_of_another_host_switches_to_its_thread() {
    let mut harness = Harness::new();
    harness.effects.clear();
    harness.event(json!({"event": "app.navigate", "data": {"threadId": "t", "hostId": HOST}}));
    assert!(harness.effects.contains(&Effect::SwitchHost {
        host: Some(HOST.into()),
        thread: Some("t".into()),
    }));
}

#[test]
fn a_setting_of_this_computer_shows_while_the_shown_host_is_away() {
    let mut harness = Harness {
        store: Store::new(Init {
            host: Some(HOST.into()),
            now: 1_000,
            ..Init::default()
        }),
        sent: Vec::new(),
        effects: Vec::new(),
    };
    harness.open_conn(Conn::Device);
    harness.store.fetch_settings();
    harness.answer_all("settings.get", settings());
    let mut changed = settings();
    changed["closeToTray"] = true.into();
    harness
        .store
        .update_settings(json!({"closeToTray": true}), |_, _| {});
    harness.answer_on(Conn::Device, "settings.update", changed.clone());
    harness.answer_on(Conn::Device, "settings.get", changed);
    assert!(harness.store.settings.as_ref().unwrap().close_to_tray);
}

#[test]
fn words_background_work_and_drops_protocol_framing() {
    let mut h = Harness::new();
    h.store.detach("claude:a", false, |_, _| {});
    let request = h.next("threads.detach");
    h.fail_saying(
        &request,
        "background_work",
        "2 background process(es) in this agent runtime are still running",
    );
    let prompt = h.store.detach_prompt.clone().unwrap();
    assert_eq!(prompt.thread_id, "claude:a");
    assert!(matches!(prompt.reason, DetachReason::Background(message)
        if message.starts_with("2 background processes are still running")));
    h.store.dismiss_detach_prompt();
    h.store.attach("claude:a");
    let request = h.next("threads.attach");
    h.fail_saying(
        &request,
        "internal",
        "JSON-RPC error -32603: out of credits",
    );
    assert_eq!(h.store.toasts.last().unwrap().text, "out of credits");
}
#[test]
fn reloading_over_background_work_asks_first() {
    let mut h = Harness::new();
    let applied = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let change = |h: &mut Harness| {
        let applied = applied.clone();
        h.store
            .set_option("claude:a", "preset", "all", move |_, done| {
                applied.borrow_mut().push(done)
            });
        let request = h.next("threads.setOption");
        h.fail_saying(&request, "background_work", "busy");
    };
    change(&mut h);
    let prompt = h.store.detach_prompt.clone().unwrap();
    assert_eq!(
        prompt.reason,
        DetachReason::Reload("preset".into(), "all".into())
    );
    assert!(applied.borrow().is_empty());
    h.store.dismiss_detach_prompt();
    assert_eq!(*applied.borrow(), [false]);

    change(&mut h);
    h.store.confirm_detach_prompt();
    h.store.dismiss_detach_prompt();
    h.answer(
        "threads.setOption",
        json!({"options": [{"id": "preset", "name": "Preset", "category": "mode",
            "currentValue": "all", "choices": []}]}),
    );
    assert_eq!(*applied.borrow(), [false, true]);
    assert!(h.store.toasts.is_empty());
}
#[test]
fn a_settings_change_that_stops_conversations_asks_first() {
    let mut h = Harness::new();
    let applied = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let result = applied.clone();
    h.store
        .update_settings(json!({"agents": {}}), move |_, done| {
            result.borrow_mut().push(done)
        });
    let request = h.next("settings.update");
    h.fail_saying(
        &request,
        "background_work",
        "2 active conversation(s) would be stopped",
    );
    let prompt = h.store.detach_prompt.clone().unwrap();
    assert!(
        matches!(prompt.reason, DetachReason::Settings { message, .. }
        if message.starts_with("2 conversations"))
    );
    assert!(applied.borrow().is_empty());
    h.store.confirm_detach_prompt();
    h.store.dismiss_detach_prompt();
    let request = h.next("settings.update");
    assert_eq!(request.params["stopActive"], true);
    h.fail(&request, "internal");
    assert_eq!(*applied.borrow(), [false]);
}

#[test]
fn an_agent_that_ignores_stop_can_be_ended() {
    let mut h = Harness::new();
    let mut running = summary("t");
    running["status"] = json!("running");
    h.answer_lists(vec![running.clone()]);
    h.store.interrupt("t");
    h.answer("threads.interrupt", json!({}));
    assert_eq!(h.store.stopping.get("t"), Some(&Stop::Asked));
    h.store.set_now(h.store.now + 9_000);
    assert_eq!(h.store.stopping.get("t"), Some(&Stop::Stuck));
    h.store.interrupt("t");
    assert_eq!(
        h.store.detach_prompt.as_ref().unwrap().reason,
        DetachReason::Stuck
    );
    h.store.confirm_detach_prompt();
    let request = h.next("threads.detach");
    assert_eq!(request.params["force"], true);
    running["status"] = json!("idle");
    h.event(json!({"event": "threads.upserted", "data": {"threads": [running]}}));
    assert!(h.store.stopping.is_empty());
}

#[test]
fn releasing_an_unresumable_session_asks_first() {
    let mut h = Harness::new();
    h.store.agents = vec![serde_json::from_value(json!({
        "id": "claude", "name": "Claude", "kind": "acp", "installed": true,
        "path": null, "version": null, "error": null,
        "auth": {"state": "unknown", "methods": [], "account": null},
        "capabilities": {"imageInput": false, "midTurnInput": false, "resume": false,
            "listSessions": false},
    }))
    .unwrap()];
    h.open_thread("claude:a", 1, vec![]);
    assert!(h.store.release_ends_conversation("claude:a"));
    h.store.request_release("claude:a");
    h.drain();
    assert_eq!(h.pending("threads.detach"), 0);
    assert_eq!(
        h.store.detach_prompt.as_ref().unwrap().reason,
        DetachReason::Final
    );
    h.store.release_thread("claude:a", false);
    h.answer("threads.detach", json!(null));
    assert!(h.store.toasts.last().unwrap().text.contains("read-only"));
}
#[test]
fn the_archived_notice_leaves_once_the_thread_is_back() {
    let mut h = Harness::new();
    let mut archived = summary("claude:a");
    archived["archived"] = true.into();
    h.event(json!({"event": "threads.upserted", "data": {"threads": [archived]}}));
    let text = "Archived".to_owned();
    h.store.toast_undo(text, "claude:a".into(), false);
    h.event(json!({"event": "threads.upserted", "data": {"threads": [summary("claude:a")]}}));
    assert!(h.store.toasts.is_empty());
}

#[test]
fn an_answer_goes_out_again_when_the_connection_returns() {
    let mut h = Harness::new();
    let allow = |option: &str| verre_proto::RequestResolution::Selected {
        option_id: option.into(),
    };
    h.store.respond("thread", "r1", allow("yes"));
    // The first choice stands while it is on its way.
    h.store.respond("thread", "r1", allow("no"));
    let first = h.next("threads.respond");
    assert_eq!(h.pending("threads.respond"), 0);
    h.store.handle(
        Conn::Device,
        Frame::Closed {
            lost: vec![first.id],
        },
    );
    let again = h.next("threads.respond");
    assert_eq!(again.params["resolution"]["optionId"], "yes");
    // It had arrived after all, which is no news.
    h.fail(&again, "not_found");
    assert!(h.store.answering.is_empty() && h.store.toasts.is_empty());

    h.store.respond("thread", "r2", allow("yes"));
    let late = h.next("threads.respond");
    h.fail(&late, "not_found");
    assert_eq!(
        h.store.toasts[0].text,
        h.store.tr("request.noLongerPending")
    );
}

#[test]
fn verre_notices_are_worded_in_the_users_language() {
    let h = Harness::new();
    let detail = json!({"verreNotice": "permissionsWidened",
        "params": {"option": "Mode", "from": "Ask", "to": "Bypass"}});
    assert_eq!(
        h.store.notice_text("raw", Some(&detail)),
        "Mode is now Bypass. It was Ask."
    );
    for detail in [None, Some(json!({"verreNotice": "future"})), Some(json!(1))] {
        assert_eq!(h.store.notice_text("raw", detail.as_ref()), "raw");
    }
}

#[test]
fn a_draft_whose_thread_ended_with_the_last_run_moves_to_a_new_one() {
    let mut h = Harness::new();
    let mut ending = summary("t");
    ending["resumable"] = json!(false);
    ending["cwd"] = json!("/work");
    h.store
        .threads
        .insert("t".into(), serde_json::from_value(ending).unwrap());
    h.type_draft("t", "unsent");
    h.store.flush();
    h.drain();
    let recovery = h.last_recovery();

    let mut h = Harness::with(Init {
        recovery: Some(recovery),
        ..Init::default()
    });
    h.answer_lists(vec![]);
    let read = h.next("threads.items");
    h.fail(&read, "not_found");
    assert!(!h.store.drafts.contains_key("t"));
    assert_eq!(
        h.store.drafts[&compose::new_draft_key(Some("/work"))].text,
        "unsent"
    );
}

#[test]
fn drafts_not_on_disk_are_reported_until_they_are() {
    let mut h = Harness::new();
    h.store.drafts_written(Some("disk full".into()));
    assert!(!h.store.would_lose_drafts(), "nothing is typed");
    h.type_draft("t", "hello");
    assert!(h.store.would_lose_drafts());
    h.store.drafts_written(None);
    assert!(!h.store.would_lose_drafts());
}

#[test]
fn a_thread_says_when_its_agent_is_off_or_removed() {
    let mut h = Harness::new();
    h.answer_lists(vec![summary("t")]);
    h.store.agents_loading = false;
    let agent = |id: &str| {
        serde_json::from_value(json!({
            "id": id, "name": id, "kind": "acp", "installed": true,
            "path": null, "version": null, "error": null,
            "auth": {"state": "unknown", "methods": [], "account": null},
            "capabilities": {"imageInput": false, "midTurnInput": false, "resume": true,
                "listSessions": false},
        }))
        .unwrap()
    };
    h.store.agents = vec![agent("claude")];
    h.store.settings =
        Some(serde_json::from_value(json!({"agents": {"codex": {"enabled": false}}})).unwrap());
    assert_eq!(h.store.agent_gone("claude"), None);
    assert_eq!(h.store.agent_gone("codex"), Some(AgentGone::TurnedOff));
    assert_eq!(h.store.agent_gone("mine"), Some(AgentGone::Removed));
}

#[test]
fn a_request_seen_but_left_unanswered_is_brought_up_again() {
    let mut h = Harness::new();
    h.open_thread("t", 1, vec![]);
    let ask = |h: &mut Harness| {
        for status in ["running", "awaiting_input"] {
            let mut thread = summary("t");
            thread["status"] = status.into();
            h.event(json!({"event": "threads.upserted", "data": {"threads": [thread]}}));
        }
        h.drain();
    };
    ask(&mut h);
    assert_eq!(h.pending("app.notify"), 0);
    h.store.set_focused(false);
    h.store.set_now(5_000);
    h.store.set_focused(true);
    h.store.set_now(50_000);
    h.drain();
    assert_eq!(h.pending("app.notify"), 0);
    h.store.set_focused(false);
    h.store.set_now(70_000);
    h.drain();
    assert_eq!(h.pending("app.notify"), 1);

    // Behind another window the thread on screen does not count as seen.
    ask(&mut h);
    assert_eq!(h.pending("app.notify"), 2);
    let (waiting, dot) = h.store.hidden_attention();
    assert_eq!((waiting, dot), (0, None));
    h.store.navigate(Route::Empty, false);
    assert_eq!(h.store.hidden_attention(), (1, Some("warning")));
}

fn panes(store: &Store) -> (Option<&str>, Option<&str>, Option<bool>) {
    let right = store.pane_in_use().map(|pane| pane.right);
    (store.route.thread(), store.beside(), right)
}

#[test]
fn a_second_thread_opens_on_the_right_and_the_panes_trade_places() {
    let mut harness = Harness::new();
    let store = &mut harness.store;
    store.set_panes_fit(true);
    let open = |store: &mut Store, id: &str| store.navigate(Route::Thread(id.into()), false);
    store.open_beside("a");
    assert_eq!(panes(store), (Some("a"), None, None));
    store.open_beside("b");
    assert_eq!(panes(store), (Some("b"), Some("a"), Some(true)));
    // The left one stays when the right one is replaced, whichever is in use.
    store.open_beside("c");
    assert_eq!(panes(store), (Some("c"), Some("a"), Some(true)));
    store.use_other_pane();
    assert_eq!(panes(store), (Some("a"), Some("c"), Some(false)));
    store.open_beside("d");
    assert_eq!(panes(store), (Some("d"), Some("a"), Some(true)));
    // Opening a thread already on screen goes to its pane; any other takes the pane in use.
    open(store, "a");
    assert_eq!(panes(store), (Some("a"), Some("d"), Some(false)));
    open(store, "e");
    assert_eq!(panes(store), (Some("e"), Some("d"), Some(false)));
    assert_eq!(
        store.pane_of("d"),
        Some(Pane {
            right: true,
            in_use: false
        })
    );
    // Each closes by its side, in use or not.
    store.close_pane(false);
    assert_eq!(panes(store), (Some("d"), None, None));
    store.open_beside("e");
    store.use_other_pane();
    store.close_pane(true);
    assert_eq!(panes(store), (Some("d"), None, None));
}

#[test]
fn a_pane_without_a_thread_gives_the_page_to_the_other() {
    let mut harness = Harness::new();
    harness.answer_lists(vec![summary("a"), summary("b")]);
    let store = &mut harness.store;
    store.set_panes_fit(true);
    store.navigate(Route::Thread("a".into()), false);
    store.open_beside("b");
    store.remove_threads(&["b".into()]);
    assert_eq!(panes(store), (Some("a"), None, None));
    store.open_beside("b");
    store.navigate(Route::Settings(SettingsSection::General), false);
    assert!(!store.split());
    assert!(!store.on_screen("a"));
    store.go_back();
    assert_eq!(panes(store), (Some("b"), Some("a"), Some(true)));
}

#[test]
fn the_new_thread_page_shares_the_window_like_a_thread() {
    let mut harness = Harness::new();
    let store = &mut harness.store;
    store.set_panes_fit(true);
    let new = |project: &str| Route::New {
        project: Some(project.into()),
        agent: None,
    };
    store.navigate(Route::Thread("a".into()), false);
    store.open_beside("b");
    store.navigate(new("D:/p"), false);
    assert_eq!(store.beside(), Some("a"));
    store.use_other_pane();
    assert_eq!(panes(store), (Some("a"), None, Some(false)));
    assert_eq!(store.beside_route(), Some(&new("D:/p")));
    assert_eq!(
        store.pane_of_new(),
        Some(Pane {
            right: true,
            in_use: false
        })
    );
    // There is one such page: asking for another project goes to it.
    store.navigate(new("D:/q"), false);
    assert_eq!(store.route, new("D:/q"));
    assert_eq!(panes(store), (None, Some("a"), Some(true)));
    // The thread its first message starts takes its place, in use or not.
    store.use_other_pane();
    assert!(!store.started_beside("c", |route| *route == new("D:/p")));
    assert!(store.started_beside("c", |route| *route == new("D:/q")));
    assert_eq!(panes(store), (Some("a"), Some("c"), Some(false)));
}

#[test]
fn going_back_to_the_start_page_shows_it_and_keeps_the_panes() {
    let mut harness = Harness::new();
    let store = &mut harness.store;
    store.set_panes_fit(true);
    store.navigate(Route::Thread("a".into()), false);
    store.open_beside("b");
    store.go_back();
    assert_eq!(store.route.thread(), Some("a"));
    store.go_back();
    assert_eq!(store.route, Route::Empty);
    assert!(!store.split());
    store.go_forward();
    assert_eq!(panes(store), (Some("a"), Some("b"), Some(false)));
}

#[test]
fn coming_back_to_two_panes_reads_both() {
    let mut harness = Harness::new();
    let store = &mut harness.store;
    store.set_focused(true);
    store.set_panes_fit(true);
    store.navigate(Route::Thread("a".into()), false);
    store.open_beside("b");
    store.navigate(Route::Settings(SettingsSection::General), false);
    store.set_unread("a");
    store.go_back();
    assert!(store.unread.is_empty());
    // A mark set by hand stays.
    store.mark_unread("a");
    store.navigate(Route::Thread("c".into()), false);
    assert!(store.unread.contains_key("a"));
}

#[test]
fn both_panes_are_read_unless_one_has_no_room() {
    let mut harness = Harness::new();
    let store = &mut harness.store;
    store.set_focused(true);
    store.set_panes_fit(true);
    store.navigate(Route::Thread("a".into()), false);
    store.open_beside("b");
    assert!(store.thread_visible("a") && store.thread_visible("b"));
    store.set_panes_fit(false);
    assert!(!store.thread_visible("a") && store.thread_visible("b"));
    store.set_unread("a");
    store.set_panes_fit(true);
    assert!(store.unread.is_empty());
}

#[test]
fn the_next_waiting_thread_goes_round_those_that_need_the_user() {
    let mut harness = Harness::new();
    let store = &mut harness.store;
    for (id, status) in [
        ("asks", "awaiting_input"),
        ("asks-too", "awaiting_input"),
        ("busy", "running"),
        ("done", "idle"),
    ] {
        let mut thread = summary(id);
        thread["status"] = status.into();
        let thread = serde_json::from_value(thread).unwrap();
        store.threads.insert(id.into(), thread);
    }
    store.set_focused(true);
    store.navigate(Route::Thread("busy".into()), false);
    store.mark_unread("done");
    let mut visited = Vec::new();
    for _ in 0..4 {
        store.open_next_waiting();
        visited.extend(store.route.thread().map(str::to_owned));
    }
    // The unread one is read once it was opened.
    assert_eq!(visited, ["asks", "asks-too", "done", "asks"]);
}

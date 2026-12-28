//! Ports of the web client's store tests, plus the rules it has no test for.

use std::sync::Arc;

use serde_json::{json, Value};
use verre_proto::rpc::ServerEvent;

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
    h.store.check_update();
    let request = h.next("app.checkUpdate");
    h.fail(&request, "agent_unavailable");
    assert_eq!(h.store.toasts.len(), 1, "an asked-for check says why");
}

#[test]
fn installing_over_running_work_asks_first() {
    let mut h = Harness::new();
    h.store.install_update(false);
    let request = h.next("app.installUpdate");
    assert_eq!(request.params, json!({}));
    h.fail(&request, "background_work");
    assert!(h.store.updates.confirm && !h.store.updates.installing);
    assert!(h.store.toasts.is_empty());
    h.store.install_update(true);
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

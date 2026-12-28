//! Machines the window does not show, followed closely enough to count and announce their threads
//! as `state/hosts.ts` does, each core's stored preferences, and why the shown host is silent.

use std::collections::{BTreeMap, HashMap};

use serde_json::{json, Value};
use verre_proto::{
    rpc::{HostCheck, ServerEvent},
    ThreadStatus, ThreadSummary,
};

use super::{Effect, Status, Store};
use crate::{
    prefs::{self, Prefs},
    thread_state::{self, Attention, NotificationKind},
    transport::{Conn, HostKey},
};

/// The key of this computer's core among the hosts.
pub(super) const THIS_COMPUTER: &str = "";
/// An unanswering shown host is diagnosed no more often than this.
const CHECK_EVERY_MS: i64 = 5_000;

#[derive(Default)]
struct Watch {
    status: Status,
    threads: HashMap<String, ThreadSummary>,
    unread: BTreeMap<String, bool>,
    ready: bool,
    loads: u64,
}

/// One core's preferences as this window last read or wrote them: `prefs.set` replaces all of
/// them, so every writer goes through the same copy.
#[derive(Default)]
struct CorePrefs {
    data: Prefs,
    writes: u64,
}

#[derive(Default)]
pub(super) struct Hosting {
    watches: BTreeMap<String, Watch>,
    cores: HashMap<String, CorePrefs>,
    check: Option<HostCheck>,
    checked_at: Option<i64>,
}

impl Hosting {
    /// Showing another host leaves this computer to be watched.
    pub(super) fn showing(host: Option<&str>) -> Self {
        let mut hosting = Self::default();
        if host.is_some() {
            hosting
                .watches
                .insert(THIS_COMPUTER.to_owned(), Watch::default());
        }
        hosting
    }
}

fn conn_of(key: &str) -> Option<Conn> {
    if key == THIS_COMPUTER {
        return Some(Conn::Device);
    }
    HostKey::parse(key).map(Conn::Watch)
}

fn follows(thread: &ThreadSummary) -> bool {
    thread.parent.is_none() && !thread_state::is_excluded_codex(thread)
}

impl Store {
    pub fn host_name(&self, id: &str) -> Option<&str> {
        self.hosts
            .iter()
            .find(|host| host.id == id)
            .map(|host| host.name.as_str())
    }

    /// The name of the host the window shows; `None` on this computer.
    pub fn shown_host_name(&self) -> Option<&str> {
        self.host_name(self.host.as_deref()?)
    }

    /// Why the shown host does not answer, once its core was asked.
    pub fn host_check(&self) -> Option<&HostCheck> {
        self.hosting.check.as_ref()
    }

    /// The state of the connection to a saved host, or with `None` to this computer.
    pub fn host_connection(&self, id: Option<&str>) -> Status {
        if id == self.host.as_deref() {
            return self.connection;
        }
        self.hosting
            .watches
            .get(id.unwrap_or(THIS_COMPUTER))
            .map_or(Status::Connecting, |watch| watch.status)
    }

    /// What waits on the machines the window does not show: how many, and whether any asks.
    pub fn waiting_elsewhere(&self) -> (u32, bool) {
        self.hosting
            .watches
            .keys()
            .map(|key| self.host_activity(key))
            .fold((0, false), |(count, urgent), (awaiting, unread)| {
                (count + awaiting + unread, urgent || awaiting > 0)
            })
    }

    /// Follows every saved host the window does not show, and forgets the removed ones.
    pub(super) fn sync_watches(&mut self) {
        let removed: Vec<String> = self
            .hosting
            .watches
            .keys()
            .filter(|key| {
                key.as_str() != THIS_COMPUTER && !self.hosts.iter().any(|host| host.id == **key)
            })
            .cloned()
            .collect();
        for key in removed {
            self.hosting.watches.remove(&key);
            self.hosting.cores.remove(&key);
            self.set_host_activity(&key, None);
            if let Some(host) = HostKey::parse(&key) {
                self.effects.push(Effect::DisconnectHost(host));
            }
        }
        let added: Vec<String> = self
            .hosts
            .iter()
            .filter(|host| Some(&host.id) != self.host.as_ref())
            .filter(|host| !self.hosting.watches.contains_key(&host.id))
            .map(|host| host.id.clone())
            .collect();
        for id in added {
            let Some(key) = HostKey::parse(&id) else {
                continue;
            };
            self.hosting.watches.insert(id, Watch::default());
            self.effects.push(Effect::ConnectHost(key));
        }
        self.touch();
    }

    pub(super) fn watch_opened(&mut self, key: &str) {
        let Some(conn) = conn_of(key) else { return };
        let Some(watch) = self.hosting.watches.get_mut(key) else {
            return;
        };
        watch.status = Status::Open;
        // Without this the core would count the window as someone looking at it.
        let hidden = json!({ "visible": false });
        self.call_on::<Value>(conn, "app.presence", hidden, |_, _| {});
        self.load_watch(key);
        self.touch();
    }

    pub(super) fn watch_closed(&mut self, key: &str) {
        if let Some(watch) = self.hosting.watches.get_mut(key) {
            watch.status = Status::Closed;
            self.touch();
        }
    }

    fn load_watch(&mut self, key: &str) {
        let Some(conn) = conn_of(key) else { return };
        let Some(watch) = self.hosting.watches.get_mut(key) else {
            return;
        };
        watch.loads += 1;
        let load = watch.loads;
        let key = key.to_owned();
        let writes = self.core_writes(&key);
        self.call_on::<Value>(conn, "prefs.get", json!({}), move |store, result| {
            let Ok(result) = result else { return };
            let stored = result
                .get("prefs")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            store.core_loaded(&key, stored.clone(), writes);
            store.call_on::<Value>(conn, "threads.active", json!({}), move |store, result| {
                let Ok(mut result) = result else { return };
                let Ok(threads) = serde_json::from_value(result["threads"].take()) else {
                    return;
                };
                store.watch_loaded(&key, load, prefs::unread(&stored), threads);
            });
        });
    }

    fn watch_loaded(
        &mut self,
        key: &str,
        load: u64,
        unread: BTreeMap<String, bool>,
        threads: Vec<ThreadSummary>,
    ) {
        let Some(watch) = self.hosting.watches.get_mut(key) else {
            return;
        };
        if watch.loads != load {
            return;
        }
        let ready = watch.ready;
        let missed: Vec<ThreadSummary> = watch
            .threads
            .values()
            .filter(|thread| ready && thread.status == ThreadStatus::Running)
            .cloned()
            .collect();
        watch.unread = unread;
        if ready {
            self.watch_merge(key, &threads);
        }
        let Some(watch) = self.hosting.watches.get_mut(key) else {
            return;
        };
        watch.threads = threads
            .iter()
            .filter(|thread| follows(thread))
            .map(|thread| (thread.id.clone(), thread.clone()))
            .collect();
        watch.ready = true;
        // Its completion was announced while the connection was down.
        for thread in missed {
            if !threads.iter().any(|running| running.id == thread.id) {
                self.watch_complete(key, &thread);
            }
        }
        self.publish_watch(key);
    }

    pub(super) fn watch_event(&mut self, key: &str, event: &ServerEvent) {
        let Some(watch) = self.hosting.watches.get(key) else {
            return;
        };
        if matches!(event, ServerEvent::AppResync {}) {
            self.load_watch(key);
            return;
        }
        if !watch.ready {
            return;
        }
        match event {
            ServerEvent::ThreadsUpserted { threads } => self.watch_merge(key, threads),
            ServerEvent::ThreadCompleted { thread } => self.watch_complete(key, thread),
            ServerEvent::ThreadsRemoved { thread_ids } => self.watch_forget(key, thread_ids),
            _ => return,
        }
        self.publish_watch(key);
    }

    fn watch_merge(&mut self, key: &str, threads: &[ThreadSummary]) {
        for thread in threads.iter().filter(|thread| follows(thread)) {
            let Some(watch) = self.hosting.watches.get_mut(key) else {
                return;
            };
            let before = watch
                .threads
                .get(&thread.id)
                .map_or(ThreadStatus::Idle, |known| known.status);
            let kind = thread_state::transition_kind(before, thread);
            if thread_state::needs_attention(thread) {
                watch.threads.insert(thread.id.clone(), thread.clone());
            } else {
                watch.threads.remove(&thread.id);
            }
            if thread.archived {
                self.watch_forget(key, std::slice::from_ref(&thread.id));
            }
            if let Some(kind) = kind {
                self.alert_elsewhere(key, thread, kind);
            }
        }
    }

    fn watch_complete(&mut self, key: &str, thread: &ThreadSummary) {
        if !thread_state::completion_counts(thread) {
            return;
        }
        let Some(watch) = self.hosting.watches.get_mut(key) else {
            return;
        };
        if !watch.unread.contains_key(&thread.id) {
            watch.unread.insert(thread.id.clone(), true);
            self.lists.badge_cleared_on_focus = false;
            self.save_watch_unread(key);
        }
        self.alert_elsewhere(key, thread, NotificationKind::Complete);
    }

    fn alert_elsewhere(&mut self, key: &str, thread: &ThreadSummary, kind: NotificationKind) {
        let host = (key != THIS_COMPUTER).then_some(key);
        self.alert(thread, kind, host, false);
    }

    fn watch_forget(&mut self, key: &str, ids: &[String]) {
        let Some(watch) = self.hosting.watches.get_mut(key) else {
            return;
        };
        let before = watch.unread.len();
        for id in ids {
            watch.unread.remove(id);
            watch.threads.remove(id);
        }
        if watch.unread.len() != before {
            self.save_watch_unread(key);
        }
    }

    fn save_watch_unread(&mut self, key: &str) {
        let (Some(conn), Some(watch)) = (conn_of(key), self.hosting.watches.get(key)) else {
            return;
        };
        let unread = watch
            .unread
            .keys()
            .map(|id| (id.clone(), Value::Bool(true)))
            .collect();
        let patch = Prefs::from_iter([("unreadCompleted".to_owned(), Value::Object(unread))]);
        let prefs = self.core_merge(key, patch);
        self.call_on::<Value>(conn, "prefs.set", json!({ "prefs": prefs }), |_, _| {});
    }

    fn publish_watch(&mut self, key: &str) {
        let Some(watch) = self.hosting.watches.get(key) else {
            return;
        };
        let awaiting: Vec<&String> = watch
            .threads
            .values()
            .filter(|thread| thread_state::attention(thread) == Some(Attention::Input))
            .map(|thread| &thread.id)
            .collect();
        let unread = watch
            .unread
            .keys()
            .filter(|id| !awaiting.contains(id))
            .count();
        let activity = (awaiting.len() as u32, unread as u32);
        self.set_host_activity(key, Some(activity));
    }

    // --- stored preferences of each core --------------------------------------------------------

    pub(super) fn core_writes(&self, key: &str) -> u64 {
        self.hosting.cores.get(key).map_or(0, |core| core.writes)
    }

    /// What a core has, unless this window wrote to it since it was asked.
    pub(super) fn core_loaded(&mut self, key: &str, stored: Prefs, writes: u64) {
        let core = self.hosting.cores.entry(key.to_owned()).or_default();
        if core.writes == writes {
            core.data = stored;
        }
    }

    /// The whole of a core's preferences with `patch` applied, ready to be written back.
    pub(super) fn core_merge(&mut self, key: &str, patch: Prefs) -> Prefs {
        let core = self.hosting.cores.entry(key.to_owned()).or_default();
        core.writes += 1;
        core.data.extend(patch);
        core.data.clone()
    }

    // --- the shown host -------------------------------------------------------------------------

    /// Finds out why the shown host is not answering, so the window can say what to do about it.
    pub(super) fn check_shown_host(&mut self) {
        let Some(id) = self.host.clone() else { return };
        if self
            .hosting
            .checked_at
            .is_some_and(|at| self.now - at < CHECK_EVERY_MS)
        {
            return;
        }
        self.hosting.checked_at = Some(self.now);
        let params = json!({ "id": id });
        self.call_on::<HostCheck>(Conn::Device, "hosts.check", params, |store, result| {
            if store.connection != Status::Open {
                store.hosting.check = result.ok();
                store.touch_lists();
            }
        });
    }

    pub(super) fn shown_host_answers(&mut self) {
        self.hosting.checked_at = None;
        self.hosting.check = None;
    }
}

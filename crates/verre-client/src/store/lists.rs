//! Lists and what follows from them: threads, projects, agents, settings, preferences, unread
//! marks and the badge.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use serde_json::{json, Value};
use verre_proto::{
    rpc::{
        AgentsResult, ErrorCode, ProjectArchiveResult, ProjectsResult, SettingsUpdateParams,
        StorageKind, StorageSetParams, StorageStatus, ThreadResult, ThreadsListResult, VoiceStatus,
    },
    Project, ThreadSource, ThreadSummary,
};

use super::{DetachPrompt, DetachReason, Effect, OptionThen, Store, Timer, ToastKind, Undo};
use crate::{
    format::path_key,
    notify,
    prefs::{self, Filters, Prefs},
    thread_state::{self, Attention},
    transport::{Conn, RequestError},
};

pub(super) const FIRST_PAGE: u32 = 500;
pub(super) const PROJECT_PAGE: u32 = 200;
const UNREAD_SCAN_PAGES: u32 = 4;

/// Settings kept by this computer whichever host is shown.
const DEVICE_SETTINGS: [&str; 7] = [
    "voice",
    "notifications",
    "notificationsEnabled",
    "closeToTray",
    "externalEditor",
    "remoteResume",
    "port",
];

#[derive(Default)]
pub(super) struct Lists {
    summary_version: u64,
    updated_at: HashMap<String, u64>,
    removed_at: HashMap<String, u64>,
    load_generation: u64,
    agents_in_flight: bool,
    pub(super) prefs_loaded: bool,
    prefs_loading: bool,
    /// Preference changes not yet stored in the core.
    prefs_pending: Prefs,
    prefs_sending: bool,
    pub(super) initial_done: bool,
    children_in_flight: HashMap<String, bool>,
    missing_children: HashMap<String, HashSet<String>>,
    pub(super) index_error_shown: bool,
    pub(super) settings_problem_shown: bool,
    pub(super) badge_cleared_on_focus: bool,
    pub(super) kept_unread: Option<String>,
    storage_writes: u64,
    storage_reading: bool,
    storage_read_again: bool,
    badge_sent: Option<(u32, bool)>,
}

impl Lists {
    pub(super) fn next_version(&mut self) -> u64 {
        self.summary_version += 1;
        self.summary_version
    }

    pub(super) fn removed(&mut self, id: &str, version: u64) {
        self.updated_at.remove(id);
        self.removed_at.insert(id.to_owned(), version);
    }
}

/// Lists still awaited before the initial ones count as settled, and the first failure.
type Meta = Rc<RefCell<(u8, Option<RequestError>)>>;

#[derive(Default)]
struct Loaded {
    page: Option<Result<ThreadsListResult, RequestError>>,
    active: Option<Result<ThreadsListResult, RequestError>>,
}

struct Scan {
    generation: u64,
    started: u64,
    page: ThreadsListResult,
    active: Vec<ThreadSummary>,
    extra: HashMap<String, ThreadSummary>,
    complete: bool,
    missing: HashSet<String>,
    pages: u32,
    cursor: Option<String>,
}

fn active_order(thread: &ThreadSummary) -> u8 {
    match thread_state::attention(thread) {
        Some(Attention::Input) => 0,
        Some(Attention::Error) => 1,
        Some(Attention::Running) => 2,
        None => 9,
    }
}

/// The sidebar's Active list.
pub fn is_active_root(
    thread: &ThreadSummary,
    filters: &Filters,
    unread: &std::collections::BTreeMap<String, bool>,
) -> bool {
    thread.parent.is_none()
        && (thread_state::needs_attention(thread) || unread.contains_key(&thread.id))
        && !thread_state::is_catalog_stub(thread)
        && (thread_state::is_busy(thread.status) || filters.show_archived || !thread.archived)
        && (thread.live || !thread.internal || filters.show_internal)
}

pub fn compare_active(a: &ThreadSummary, b: &ThreadSummary) -> std::cmp::Ordering {
    active_order(a)
        .cmp(&active_order(b))
        .then_with(|| active_time(b).cmp(&active_time(a)))
        .then_with(|| a.id.cmp(&b.id))
}

/// A working thread's `updated_at` moves with every streamed piece, so it keeps its place by age.
fn active_time(thread: &ThreadSummary) -> i64 {
    if thread_state::is_busy(thread.status) {
        thread.created_at.unwrap_or(0)
    } else {
        thread.updated_at
    }
}

impl Store {
    // --- summaries ------------------------------------------------------------------------------

    pub(crate) fn merge_summaries(&mut self, threads: Vec<ThreadSummary>) {
        let threads: Vec<_> = threads
            .into_iter()
            .filter(|thread| !thread_state::is_excluded_codex(thread))
            .collect();
        if threads.is_empty() {
            return;
        }
        self.notice_transitions(&threads);
        let version = self.lists.next_version();
        let mut unread_changed = false;
        for thread in threads {
            self.lists.updated_at.insert(thread.id.clone(), version);
            self.lists.removed_at.remove(&thread.id);
            if thread.archived && self.unread.remove(&thread.id).is_some() {
                unread_changed = true;
            }
            // An "archived" notice leaves with the archived state, however the thread came back.
            if !thread.archived {
                self.toasts.retain(|toast| {
                    !matches!(&toast.undo,
                        Some(Undo::Archive { thread_id, .. }) if *thread_id == thread.id)
                });
            }
            if let Some(open) = self.open.get_mut(&thread.id) {
                open.summary = thread.clone();
                open.revision += 1;
            }
            if !crate::thread_state::is_busy(thread.status) {
                self.stopping.remove(&thread.id);
            }
            self.threads.insert(thread.id.clone(), thread);
        }
        if unread_changed {
            self.save_unread();
        }
        self.touch_lists();
    }

    fn notice_transitions(&mut self, threads: &[ThreadSummary]) {
        if !self.threads_loaded {
            return;
        }
        let host = self.host.clone();
        for thread in threads {
            let before = self
                .threads
                .get(&thread.id)
                .or_else(|| self.open.get(&thread.id).map(|open| &open.summary))
                .map(|known| known.status);
            let kind = before.and_then(|status| thread_state::transition_kind(status, thread));
            if let Some(kind) = kind {
                let visible = self.thread_visible(&thread.id);
                if kind == thread_state::NotificationKind::Input && visible {
                    self.quiet_requests.insert(thread.id.clone());
                } else {
                    self.quiet_requests.remove(&thread.id);
                }
                self.alert(thread, kind, host.as_deref(), visible);
            }
        }
    }

    // --- unread ---------------------------------------------------------------------------------

    pub(crate) fn set_unread(&mut self, thread_id: &str) {
        self.lists.badge_cleared_on_focus = false;
        self.unread.insert(thread_id.to_owned(), true);
        self.save_unread();
    }

    pub fn clear_unread(&mut self, thread_id: &str) {
        if self.lists.kept_unread.as_deref() == Some(thread_id) {
            self.lists.kept_unread = None;
        }
        if self.unread.remove(thread_id).is_some() {
            self.save_unread();
        }
    }

    /// Marks a thread to come back to; opening it again clears the mark.
    pub fn mark_unread(&mut self, thread_id: &str) {
        if self.on_screen(thread_id) {
            self.lists.kept_unread = Some(thread_id.to_owned());
        }
        if !self.unread.contains_key(thread_id) {
            self.set_unread(thread_id);
        }
        self.touch();
    }

    pub fn restore_unread(&mut self, thread_id: &str) {
        let restorable = self
            .threads
            .get(thread_id)
            .is_some_and(|thread| !thread.archived && thread.parent.is_none());
        if restorable && !self.thread_visible(thread_id) && !self.unread.contains_key(thread_id) {
            self.set_unread(thread_id);
        }
    }

    pub(super) fn drop_kept_unread(&mut self) {
        let kept = self.lists.kept_unread.take();
        self.lists.kept_unread = kept.filter(|id| self.on_screen(id));
    }

    pub(super) fn save_unread(&mut self) {
        let value: serde_json::Map<String, Value> = self
            .unread
            .keys()
            .map(|id| (id.clone(), Value::Bool(true)))
            .collect();
        self.save_pref("unreadCompleted", Value::Object(value), false);
    }

    // --- preferences ----------------------------------------------------------------------------

    /// Stores one preference, keeping every other key as it is.
    pub fn save_pref(&mut self, key: &str, value: Value, immediate: bool) {
        self.prefs.insert(key.to_owned(), value.clone());
        self.lists.prefs_pending.insert(key.to_owned(), value);
        self.reparse_prefs();
        self.lists_revision += 1;
        if immediate {
            self.flush_prefs();
        } else if self.lists.prefs_loaded {
            self.schedule(300, Timer::Prefs);
        }
        self.touch();
    }

    fn reparse_prefs(&mut self) {
        self.ui = prefs::Ui::parse(&self.prefs);
        self.filters = Filters::parse(self.prefs.get("filters"));
    }

    /// [`Store::flush`] before quitting, when no answer to an earlier write will arrive to send
    /// what changed since.
    pub fn flush_for_exit(&mut self) {
        self.lists.prefs_sending = false;
        self.flush();
    }

    pub fn flush_prefs(&mut self) {
        self.timers.retain(|(_, timer)| *timer != Timer::Prefs);
        if !self.lists.prefs_loaded
            || self.lists.prefs_pending.is_empty()
            || self.lists.prefs_sending
        {
            return;
        }
        let sent = std::mem::take(&mut self.lists.prefs_pending);
        self.lists.prefs_sending = true;
        // Each core also keeps its own machine's half, which writing only ours would wipe.
        let (device, host) = match self.host.clone() {
            Some(id) => {
                let (device, host) = prefs::split(&self.prefs);
                (
                    self.core_merge(super::hosts::THIS_COMPUTER, device),
                    self.core_merge(&id, host),
                )
            }
            None => (self.prefs.clone(), Prefs::new()),
        };
        let (device_changed, host_changed) = if self.host.is_some() {
            let (device, host) = prefs::split(&sent);
            (!device.is_empty(), !host.is_empty())
        } else {
            (true, false)
        };
        let finish = move |store: &mut Store, result: Result<Value, RequestError>| {
            store.lists.prefs_sending = false;
            if result.is_err() {
                // Kept for the next flush; later changes of the same key win.
                for (key, value) in sent {
                    store.lists.prefs_pending.entry(key).or_insert(value);
                }
            } else if !store.lists.prefs_pending.is_empty() {
                store.flush_prefs();
            }
        };
        match (device_changed, host_changed) {
            (true, true) => {
                self.call_on::<Value>(
                    Conn::Device,
                    "prefs.set",
                    json!({ "prefs": device }),
                    |_, _| {},
                );
                self.call_on::<Value>(Conn::Host, "prefs.set", json!({ "prefs": host }), finish);
            }
            (false, true) => {
                self.call_on::<Value>(Conn::Host, "prefs.set", json!({ "prefs": host }), finish)
            }
            _ => self.call_on::<Value>(
                Conn::Device,
                "prefs.set",
                json!({ "prefs": device }),
                finish,
            ),
        }
    }

    /// Stored preferences win; if a core has none yet, what was chosen since launch is uploaded.
    fn connect_prefs(&mut self, stored: Option<Prefs>) {
        match stored.filter(|stored| !stored.is_empty()) {
            Some(mut stored) => {
                for (key, value) in &self.lists.prefs_pending {
                    stored.insert(key.clone(), value.clone());
                }
                for (key, value) in std::mem::take(&mut self.prefs) {
                    stored.entry(key).or_insert(value);
                }
                self.prefs = stored;
            }
            None => self.lists.prefs_pending = self.prefs.clone(),
        }
        self.lists.prefs_loaded = true;
        let mut unread = prefs::unread(&self.prefs);
        unread.extend(std::mem::take(&mut self.unread));
        self.unread = unread;
        self.reparse_prefs();
        self.lists_revision += 1;
        self.flush_prefs();
        self.startup_problems();
    }

    fn load_prefs(&mut self, then: impl FnOnce(&mut Store, bool) + 'static) {
        let prefs_of = |value: Value| -> Option<Prefs> {
            value.get("prefs").and_then(Value::as_object).cloned()
        };
        let shown = self.host.clone();
        let writes = self.core_writes(super::hosts::THIS_COMPUTER);
        self.call_on::<Value>(
            Conn::Device,
            "prefs.get",
            json!({}),
            move |store, device| {
                let Ok(device) = device else {
                    return then(store, false);
                };
                let device = prefs_of(device);
                let Some(id) = shown else {
                    store.connect_prefs(device);
                    return then(store, true);
                };
                let stored = device.clone().unwrap_or_default();
                store.core_loaded(super::hosts::THIS_COMPUTER, stored, writes);
                let writes = store.core_writes(&id);
                store.call_on::<Value>(Conn::Host, "prefs.get", json!({}), move |store, host| {
                    let Ok(host) = host else {
                        return then(store, false);
                    };
                    let host = prefs_of(host).unwrap_or_default();
                    store.core_loaded(&id, host.clone(), writes);
                    let mut merged = prefs::split(&device.unwrap_or_default()).0;
                    merged.extend(prefs::split(&host).1);
                    store.connect_prefs(Some(merged));
                    then(store, true);
                });
            },
        );
    }

    /// Nothing chosen in this window is still on its way to a core.
    pub fn prefs_settled(&self) -> bool {
        !self.lists.prefs_loaded
            || (self.lists.prefs_pending.is_empty() && !self.lists.prefs_sending)
    }

    // --- settings -------------------------------------------------------------------------------

    /// Settings as the window shows them: the shown host's, with this computer's own keys.
    pub fn fetch_settings(&mut self) {
        if self.host.is_none() {
            self.call::<verre_proto::rpc::Settings>("settings.get", json!({}), |store, result| {
                if let Ok(settings) = result {
                    store.set_settings(settings);
                }
            });
            return;
        }
        self.call_on::<Value>(Conn::Device, "settings.get", json!({}), |store, device| {
            let Ok(device) = device else { return };
            if let Ok(settings) = serde_json::from_value(device.clone()) {
                store.device_settings = Some(settings);
            }
            // What this computer owns shows now, even while the host is away.
            let shown = store.settings.as_ref().map(serde_json::to_value);
            if let Some(Ok(shown)) = shown {
                if let Some(settings) = merge_settings(&device, shown) {
                    store.settings = Some(settings);
                    store.touch_lists();
                }
            }
            store.call_on::<Value>(Conn::Host, "settings.get", json!({}), move |store, host| {
                if let Some(settings) = host.ok().and_then(|host| merge_settings(&device, host)) {
                    store.settings = Some(settings);
                    store.touch_lists();
                }
            });
        });
    }

    pub fn set_settings(&mut self, settings: verre_proto::rpc::Settings) {
        self.device_settings = Some(settings.clone());
        self.settings = Some(settings);
        self.touch_lists();
    }

    /// Applies a settings patch, each part on the core that owns it.
    pub fn update_settings(&mut self, patch: Value, then: impl FnOnce(&mut Store, bool) + 'static) {
        self.apply_settings(patch, false, Box::new(then));
    }

    /// A change that stops conversations asks first, and then goes out again with `stop_active`.
    pub(super) fn apply_settings(&mut self, patch: Value, stop_active: bool, then: OptionThen) {
        let whole = patch.clone();
        let refused = move |store: &mut Store, error: RequestError, then: OptionThen| {
            if stop_active || !error.is(ErrorCode::BackgroundWork) {
                store.toast_error(error.message);
                return then(store, false);
            }
            store.detach_prompt = Some(DetachPrompt {
                thread_id: String::new(),
                reason: DetachReason::Settings {
                    patch: whole,
                    message: error.message,
                },
            });
            store.detach_then = Some(then);
            store.touch();
        };
        let params = move |patch: Value| SettingsUpdateParams {
            patch,
            stop_active: stop_active.then_some(true),
        };
        if self.host.is_none() {
            self.call::<verre_proto::rpc::Settings>(
                "settings.update",
                params(patch),
                move |store, result| match result {
                    Ok(settings) => {
                        store.set_settings(settings);
                        then(store, true);
                    }
                    Err(error) => refused(store, error, then),
                },
            );
            return;
        }
        let Value::Object(patch) = patch else { return };
        let (device, host): (serde_json::Map<_, _>, serde_json::Map<_, _>) = patch
            .into_iter()
            .partition(|(key, _)| DEVICE_SETTINGS.contains(&key.as_str()));
        let update_host = move |store: &mut Store, host: serde_json::Map<String, Value>| {
            if host.is_empty() {
                store.fetch_settings();
                return then(store, true);
            }
            store.call_on::<Value>(
                Conn::Host,
                "settings.update",
                params(Value::Object(host)),
                move |store, result| {
                    store.fetch_settings();
                    match result {
                        Ok(_) => then(store, true),
                        Err(error) => refused(store, error, then),
                    }
                },
            );
        };
        if device.is_empty() {
            update_host(self, host);
            return;
        }
        self.call_on::<Value>(
            Conn::Device,
            "settings.update",
            params(Value::Object(device)),
            move |store, result| match result {
                Ok(_) => update_host(store, host),
                Err(error) => store.toast_error(error.message),
            },
        );
    }

    // --- startup --------------------------------------------------------------------------------

    pub(super) fn load_lists(&mut self) {
        self.fetch_agents(false);
        let meta: Rc<RefCell<(u8, Option<RequestError>)>> = Rc::default();
        let after_meta = meta.clone();
        self.call::<ProjectsResult>("projects.list", json!({}), move |store, result| {
            match result {
                Ok(result) => {
                    store.projects = result.projects;
                    store.touch_lists();
                }
                Err(error) => after_meta.borrow_mut().1 = Some(error),
            }
            after_meta.borrow_mut().0 += 1;
            store.lists_progress(&after_meta);
        });
        self.fetch_settings();
        self.call::<VoiceStatus>("voice.status", json!({}), |store, result| {
            if let Ok(voice) = result {
                store.voice = Some(voice);
            }
        });
        let meta = meta.clone();
        let threads = move |store: &mut Store| {
            if store.connection != super::Status::Open {
                return;
            }
            store.load_threads(Some(meta));
        };
        if self.lists.prefs_loaded {
            self.flush_prefs();
            threads(self);
        } else if !self.lists.prefs_loading {
            self.lists.prefs_loading = true;
            self.load_prefs(move |store, _| {
                store.lists.prefs_loading = false;
                threads(store);
            });
        }
    }

    /// The initial lists count as settled once both the meta lists and the threads arrived, or
    /// failed for good.
    fn lists_progress(&mut self, meta: &Rc<RefCell<(u8, Option<RequestError>)>>) {
        let (done, error) = {
            let state = meta.borrow();
            (state.0 >= 2, state.1.clone())
        };
        if !done {
            return;
        }
        match error {
            Some(error) if error.is_disconnected() => {}
            Some(error) => {
                self.toast_error(error.message);
                self.mark_initial_lists_settled();
            }
            None => self.mark_initial_lists_settled(),
        }
    }

    fn mark_initial_lists_settled(&mut self) {
        if self.lists.initial_done {
            return;
        }
        self.lists.initial_done = true;
        self.resume_waiting_opens();
    }

    pub fn fetch_agents(&mut self, refresh: bool) {
        if !refresh && self.lists.agents_in_flight {
            return;
        }
        if !refresh {
            self.lists.agents_in_flight = true;
        }
        self.agents_loading = true;
        let method = if refresh {
            "agents.refresh"
        } else {
            "agents.list"
        };
        self.call::<AgentsResult>(method, json!({}), move |store, result| {
            if !refresh {
                store.lists.agents_in_flight = false;
            }
            store.agents_loading = false;
            match result {
                Ok(result) => {
                    store.agents = result.agents;
                    store.touch_lists();
                }
                Err(error) => store.toast_error(error.message),
            }
        });
    }

    /// Detects the agents again and keeps what comes back; `then` hears why it could not.
    pub fn refresh_agents(&mut self, then: impl FnOnce(&mut Store, Result<(), String>) + 'static) {
        self.call::<AgentsResult>("agents.refresh", json!({}), |store, result| match result {
            Ok(result) => {
                store.agents = result.agents;
                store.agents_loading = false;
                store.touch_lists();
                then(store, Ok(()));
            }
            Err(error) => then(store, Err(error.message)),
        });
    }

    // --- thread lists ---------------------------------------------------------------------------

    /// Sidebar lists hold root threads only, so child sessions never eat into a page.
    fn root_list_params(&self) -> serde_json::Map<String, Value> {
        let mut params = serde_json::Map::new();
        params.insert("includeArchived".into(), true.into());
        params.insert("includeChildren".into(), false.into());
        params.insert("includeInternal".into(), self.filters.show_internal.into());
        if !self.filters.sources.is_empty() {
            let sources: Vec<Value> = self
                .filters
                .sources
                .iter()
                .map(|source| prefs::source_name(*source).into())
                .collect();
            params.insert("sources".into(), sources.into());
        }
        params
    }

    pub(super) fn load_threads(&mut self, meta: Option<Meta>) {
        self.lists.load_generation += 1;
        let generation = self.lists.load_generation;
        let started = self.lists.summary_version;
        let mut params = self.root_list_params();
        params.insert("limit".into(), FIRST_PAGE.into());
        let loaded: Rc<RefCell<Loaded>> = Rc::default();
        let join = Rc::new(move |store: &mut Store, loaded: &Rc<RefCell<Loaded>>| {
            let (page, active) = {
                let mut state = loaded.borrow_mut();
                if state.page.is_none() || state.active.is_none() {
                    return;
                }
                (state.page.take().unwrap(), state.active.take().unwrap())
            };
            if generation != store.lists.load_generation {
                return;
            }
            let active = match active {
                Err(error) if error.is(ErrorCode::NotFound) => Ok(Vec::new()),
                other => other.map(|result| result.threads),
            };
            match (page, active) {
                (Ok(page), Ok(active)) => {
                    store.verify_unread(generation, started, page, active, meta.clone())
                }
                (Err(error), _) | (_, Err(error)) => {
                    if let Some(meta) = &meta {
                        let mut state = meta.borrow_mut();
                        state.0 += 1;
                        state.1 = Some(error);
                        drop(state);
                        store.lists_progress(meta);
                    } else if !error.is_disconnected() {
                        store.toast_error(error.message);
                    }
                }
            }
        });
        let (first, second) = (loaded.clone(), loaded);
        let join_first = join.clone();
        self.call::<ThreadsListResult>("threads.list", params, move |store, result| {
            first.borrow_mut().page = Some(result);
            join_first(store, &first);
        });
        self.call::<ThreadsListResult>("threads.active", json!({}), move |store, result| {
            second.borrow_mut().active = Some(result);
            join(store, &second);
        });
    }

    /// Unread marks of threads outside the first page are looked up before they are trusted.
    fn verify_unread(
        &mut self,
        generation: u64,
        started: u64,
        page: ThreadsListResult,
        active: Vec<ThreadSummary>,
        meta: Option<Meta>,
    ) {
        let known: HashSet<&str> = page
            .threads
            .iter()
            .chain(&active)
            .map(|thread| thread.id.as_str())
            .collect();
        let missing: HashSet<String> = self
            .unread
            .keys()
            .filter(|id| {
                !known.contains(id.as_str())
                    && self.lists.updated_at.get(*id).copied().unwrap_or(0) <= started
            })
            .cloned()
            .collect();
        let complete = self.filters.sources.is_empty()
            && self.filters.show_internal
            && page.next_cursor.is_none();
        let scan = Scan {
            generation,
            started,
            page,
            active,
            extra: HashMap::new(),
            complete,
            missing,
            pages: 0,
            cursor: None,
        };
        self.scan_unread(scan, meta);
    }

    fn scan_unread(&mut self, mut scan: Scan, meta: Option<Meta>) {
        if scan.missing.is_empty() || scan.complete || scan.pages >= UNREAD_SCAN_PAGES {
            self.apply_threads(scan);
            if let Some(meta) = meta {
                meta.borrow_mut().0 += 1;
                self.lists_progress(&meta);
            }
            return;
        }
        let mut params = json!({
            "includeArchived": true,
            "includeChildren": false,
            "includeInternal": true,
            "limit": FIRST_PAGE,
        });
        if let Some(cursor) = &scan.cursor {
            params["cursor"] = cursor.as_str().into();
        }
        self.call::<ThreadsListResult>("threads.list", params, move |store, result| {
            if scan.generation != store.lists.load_generation {
                return;
            }
            let Ok(result) = result else {
                scan.pages = UNREAD_SCAN_PAGES;
                return store.scan_unread(scan, meta);
            };
            scan.pages += 1;
            for thread in result.threads {
                if scan.missing.remove(&thread.id) {
                    scan.extra.insert(thread.id.clone(), thread);
                }
            }
            match result.next_cursor {
                Some(cursor) => scan.cursor = Some(cursor),
                None => scan.complete = true,
            }
            store.scan_unread(scan, meta);
        });
    }

    fn apply_threads(&mut self, scan: Scan) {
        let Scan {
            started,
            page,
            active,
            mut extra,
            complete,
            ..
        } = scan;
        let latest = std::mem::take(&mut self.threads);
        let lists = &self.lists;
        let removed_during_load =
            |id: &str| lists.removed_at.get(id).copied().unwrap_or(0) > started;
        let keep_newer = |thread: ThreadSummary| {
            let newer = lists.updated_at.get(&thread.id).copied().unwrap_or(0) > started;
            match latest.get(&thread.id).filter(|_| newer) {
                Some(current) => current.clone(),
                None => thread,
            }
        };
        let in_progress = |thread: &ThreadSummary| {
            thread.parent.is_none() && (thread_state::needs_attention(thread) || thread.live)
        };

        let mut map: HashMap<String, ThreadSummary> = HashMap::new();
        for thread in latest.values() {
            let child_of_open = thread
                .parent
                .as_ref()
                .is_some_and(|parent| self.open.contains_key(&parent.thread_id));
            if child_of_open || in_progress(thread) {
                map.insert(thread.id.clone(), thread.clone());
            }
        }
        for open in self.open.values() {
            let summary = &open.summary;
            if in_progress(summary) && !removed_during_load(&summary.id) {
                map.entry(summary.id.clone())
                    .or_insert_with(|| keep_newer(summary.clone()));
            }
        }
        for thread in page.threads {
            if !thread_state::is_excluded_codex(&thread) && !removed_during_load(&thread.id) {
                map.insert(thread.id.clone(), keep_newer(thread));
            }
        }
        for thread in active {
            if !thread_state::is_excluded_codex(&thread) && !removed_during_load(&thread.id) {
                map.entry(thread.id.clone())
                    .or_insert_with(|| keep_newer(thread));
            }
        }
        for (id, version) in &lists.updated_at {
            if *version > started && !removed_during_load(id) {
                if let Some(current) = latest.get(id) {
                    map.insert(id.clone(), current.clone());
                }
            }
        }

        let mut unread_changed = false;
        let marked: Vec<String> = self.unread.keys().cloned().collect();
        for id in marked {
            let verified = map
                .get(&id)
                .cloned()
                .or_else(|| extra.remove(&id).map(keep_newer));
            let drop_mark = match verified {
                Some(thread) => {
                    let gone = thread.archived
                        || thread.parent.is_some()
                        || thread_state::is_excluded_codex(&thread);
                    if !gone {
                        map.entry(id.clone()).or_insert(thread);
                    }
                    gone
                }
                None if complete || removed_during_load(&id) => true,
                None => {
                    if let Some(current) = latest.get(&id).filter(|thread| !thread.archived) {
                        map.entry(id.clone()).or_insert_with(|| current.clone());
                    }
                    false
                }
            };
            if drop_mark {
                self.unread.remove(&id);
                unread_changed = true;
            }
        }
        self.threads = map;
        self.threads_loaded = true;
        self.threads_cursor = page.next_cursor;
        self.project_cursors.clear();
        if unread_changed {
            self.save_unread();
        }
        self.rescue_ended_drafts();
        self.touch_lists();
    }

    /// Next page of the flat, newest-first list.
    pub fn load_more_threads(&mut self) {
        let Some(cursor) = self.threads_cursor.clone() else {
            return;
        };
        if self.loading_more {
            return;
        }
        self.loading_more = true;
        let mut params = self.root_list_params();
        params.insert("limit".into(), FIRST_PAGE.into());
        params.insert("cursor".into(), cursor.into());
        self.call::<ThreadsListResult>("threads.list", params, |store, result| {
            store.loading_more = false;
            match result {
                Ok(page) => {
                    store.threads_cursor = page.next_cursor;
                    store.lists_revision += 1;
                    store.merge_summaries(page.threads);
                }
                Err(error) => store.toast_error(error.message),
            }
        });
    }

    /// More threads of one project, independent of the flat list.
    pub fn load_project_threads(&mut self, path: &str) {
        let cursor = self.project_cursors.get(path).cloned();
        if cursor == Some(None) || self.loading_more {
            return;
        }
        self.loading_more = true;
        let mut params = self.root_list_params();
        params.insert("projectPath".into(), path.into());
        params.insert("limit".into(), PROJECT_PAGE.into());
        if let Some(Some(cursor)) = cursor {
            params.insert("cursor".into(), cursor.into());
        }
        let path = path.to_owned();
        self.call::<ThreadsListResult>("threads.list", params, move |store, result| {
            store.loading_more = false;
            match result {
                Ok(page) => {
                    store.project_cursors.insert(path, page.next_cursor);
                    store.lists_revision += 1;
                    store.merge_summaries(page.threads);
                }
                Err(error) => store.toast_error(error.message),
            }
        });
    }

    // --- children -------------------------------------------------------------------------------

    /// Every session linked to a parent, including ones no tool call points at.
    pub fn load_children(&mut self, parent: &str) {
        if let Some(dirty) = self.lists.children_in_flight.get_mut(parent) {
            *dirty = true;
            return;
        }
        self.lists
            .children_in_flight
            .insert(parent.to_owned(), false);
        self.read_children(parent.to_owned());
    }

    fn read_children(&mut self, parent: String) {
        let params = json!({
            "parentId": parent,
            "includeChildren": true,
            "includeInternal": true,
            "includeArchived": true,
            "limit": 100,
        });
        self.call::<ThreadsListResult>("threads.list", params, move |store, result| {
            let dirty = store
                .lists
                .children_in_flight
                .get(&parent)
                .copied()
                .unwrap_or(false);
            match result {
                Ok(page) => {
                    store.merge_summaries(page.threads);
                    if dirty {
                        store.lists.children_in_flight.insert(parent.clone(), false);
                        store.read_children(parent);
                        return;
                    }
                    let found: Vec<String> = store.threads.keys().cloned().collect();
                    if let Some(tracked) = store.lists.missing_children.get_mut(&parent) {
                        for id in found {
                            tracked.remove(&id);
                        }
                        if tracked.is_empty() {
                            store.lists.missing_children.remove(&parent);
                        }
                    }
                }
                Err(_) => {
                    store.lists.missing_children.remove(&parent);
                }
            }
            store.lists.children_in_flight.remove(&parent);
        });
    }

    pub(super) fn forget_missing_children(&mut self, parent: &str) {
        self.lists.missing_children.remove(parent);
    }

    pub(super) fn sync_missing_children(
        &mut self,
        parent: &str,
        items: &[verre_proto::Item],
        child_count: Option<u32>,
        previous: Option<u32>,
    ) {
        let attempted = self.lists.missing_children.get(parent);
        let mut missing = Vec::new();
        for item in items {
            if let verre_proto::ItemKind::ToolCall(call) = &item.kind {
                for child in &call.child_thread_ids {
                    if !self.threads.contains_key(child)
                        && !attempted.is_some_and(|tried| tried.contains(child))
                    {
                        missing.push(child.clone());
                    }
                }
            }
        }
        let grew = child_count.is_some_and(|count| {
            count > previous.unwrap_or(0)
                && (self
                    .threads
                    .values()
                    .filter(|thread| {
                        thread
                            .parent
                            .as_ref()
                            .is_some_and(|p| p.thread_id == parent)
                    })
                    .count() as u32)
                    < count
        });
        if missing.is_empty() && !grew {
            return;
        }
        if !missing.is_empty() {
            self.lists
                .missing_children
                .entry(parent.to_owned())
                .or_default()
                .extend(missing);
        }
        self.load_children(parent);
    }

    // --- projects -------------------------------------------------------------------------------

    pub fn hidden_project_keys(&self) -> HashSet<String> {
        self.projects
            .iter()
            .filter(|project| project.hidden)
            .map(|project| path_key(&project.path))
            .collect()
    }

    pub fn add_project(
        &mut self,
        path: &str,
        then: impl FnOnce(&mut Store, Result<Project, RequestError>) + 'static,
    ) {
        self.call::<Project>(
            "projects.add",
            json!({ "path": path }),
            move |store, result| {
                if let Ok(project) = &result {
                    if !store
                        .projects
                        .iter()
                        .any(|known| known.path == project.path)
                    {
                        store.projects.push(project.clone());
                        store.touch_lists();
                    }
                }
                then(store, result);
            },
        );
    }

    /// Calls back with false when the folder stays listed because sessions still point at it.
    pub fn remove_project(&mut self, path: &str, then: impl FnOnce(&mut Store, bool) + 'static) {
        let path = path.to_owned();
        self.call::<Value>(
            "projects.remove",
            json!({ "path": path }),
            move |store, result| {
                if let Err(error) = result {
                    return store.toast_error(error.message);
                }
                store.call::<ProjectsResult>("projects.list", json!({}), move |store, result| {
                    match result {
                        Ok(result) => {
                            store.projects = result.projects;
                            store.touch_lists();
                            let gone = !store.projects.iter().any(|project| project.path == path);
                            then(store, gone);
                        }
                        Err(error) => store.toast_error(error.message),
                    }
                });
            },
        );
    }

    pub fn update_project(&mut self, path: &str, patch: Value) {
        let mut params = patch;
        params["path"] = path.into();
        let path = path.to_owned();
        self.call::<Project>(
            "projects.update",
            params,
            move |store, result| match result {
                Ok(project) => {
                    if let Some(known) = store.projects.iter_mut().find(|p| p.path == path) {
                        *known = project;
                        store.touch_lists();
                    }
                }
                Err(error) => store.toast_error(error.message),
            },
        );
    }

    /// Opens the sidebar folder of a thread just started, so it is seen; a worktree belongs to
    /// its main checkout.
    pub(crate) fn show_project_of(&mut self, cwd: &str) {
        let key = path_key(cwd);
        let main = self
            .worktrees
            .values()
            .find(|info| info.is_repo && info.worktrees.iter().any(|wt| path_key(&wt.path) == key))
            .and_then(|info| info.main_root.as_deref().map(path_key));
        let owner = main.unwrap_or(key);
        let project = self
            .projects
            .iter()
            .find(|project| path_key(&project.path) == owner)
            .map(|project| project.path.clone());
        if let Some(path) = project {
            self.set_project_expanded(&path, true);
        }
    }
    /// Records an explicit choice so the default expand rule no longer applies to this project.
    pub fn set_project_expanded(&mut self, path: &str, expanded: bool) {
        let mut map = self
            .prefs
            .get("projectExpanded")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        map.insert(path.to_owned(), expanded.into());
        self.save_pref("projectExpanded", Value::Object(map), false);
    }

    pub fn set_sidebar_group_open(&mut self, key: &str, open: bool) {
        let mut map = self
            .prefs
            .get("sidebarGroupsOpen")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        map.insert(key.to_owned(), open.into());
        self.save_pref("sidebarGroupsOpen", Value::Object(map), false);
    }

    /// Archives a project's idle chats and says what happened, with Undo and Retry.
    pub fn archive_project(&mut self, path: &str, ids: Option<Vec<String>>) {
        let folder = path.to_owned();
        self.archive_project_threads(path, ids, move |store, result| {
            let result = match result {
                Ok(result) => result,
                Err(error) => return store.toast_error(error.message),
            };
            let failed: Vec<String> = result.failures.keys().cloned().collect();
            if let Some(first) = result.failures.values().next() {
                let count = failed.len().to_string();
                let message = store.trv("sidebar.archiveFailed", &[("count", &count)]);
                let text = format!("{message} {first}");
                let retry = Undo::RetryArchive {
                    path: folder,
                    ids: failed,
                };
                store.toast_action(ToastKind::Error, text, retry);
                if result.archived_count == 0 {
                    return;
                }
            }
            if result.archived_count == 0 {
                let message = store.tr("sidebar.archiveProjectEmpty");
                return store.toast_info(message);
            }
            let count = result.archived_count.to_string();
            let message = store.trv("sidebar.archiveProjectDone", &[("count", &count)]);
            if result.archived_thread_ids.is_empty() {
                store.toast_success(message);
            } else {
                let undo = Undo::Archived(result.archived_thread_ids);
                store.toast_action(ToastKind::Success, message, undo);
            }
        });
    }

    pub fn archive_project_threads(
        &mut self,
        path: &str,
        thread_ids: Option<Vec<String>>,
        then: impl FnOnce(&mut Store, Result<ProjectArchiveResult, RequestError>) + 'static,
    ) {
        let mut params = json!({ "path": path });
        if let Some(ids) = thread_ids {
            params["threadIds"] = ids.into();
        }
        self.call("projects.archiveThreads", params, then);
    }

    /// Archives or restores threads one by one; reports the ones that failed and the first error.
    pub fn set_threads_archived(
        &mut self,
        mut ids: Vec<String>,
        archived: bool,
        then: impl FnOnce(&mut Store, Vec<String>, Option<String>) + 'static,
    ) {
        ids.reverse();
        self.archive_next(ids, archived, Vec::new(), None, Box::new(then));
    }

    #[allow(clippy::type_complexity)]
    fn archive_next(
        &mut self,
        mut ids: Vec<String>,
        archived: bool,
        mut failed: Vec<String>,
        first_error: Option<String>,
        then: Box<dyn FnOnce(&mut Store, Vec<String>, Option<String>)>,
    ) {
        let Some(id) = ids.pop() else {
            return then(self, failed, first_error);
        };
        self.call::<ThreadResult>(
            "threads.update",
            json!({ "threadId": id, "archived": archived }),
            move |store, result| {
                let first_error = match result {
                    Ok(result) => {
                        store.merge_summaries(vec![result.thread]);
                        first_error
                    }
                    Err(error) => {
                        failed.push(id);
                        first_error.or(Some(error.message))
                    }
                };
                store.archive_next(ids, archived, failed, first_error, then);
            },
        );
    }

    // --- filters --------------------------------------------------------------------------------

    pub fn set_filters(&mut self, filters: Filters) {
        let reload = filters.show_internal != self.filters.show_internal
            || filters.sources != self.filters.sources;
        self.save_pref("filters", filters.to_value(), true);
        if reload && (self.lists.prefs_loaded || self.threads_loaded) {
            self.load_threads(None);
        }
    }

    // --- storage --------------------------------------------------------------------------------

    /// Where quick chats live decides which threads the sidebar lists as quick chats.
    pub fn set_storage(&mut self, storage: StorageStatus) {
        self.lists.storage_writes += 1;
        let mut dirs = vec![storage.quick_chats.path.clone()];
        dirs.extend(
            storage
                .earlier_quick_chats
                .iter()
                .map(|folder| folder.path.clone()),
        );
        if let Some(app) = &mut self.app {
            app.quick_chat_dirs = dirs;
        }
        self.storage = Some(storage);
        self.storage_error = None;
        self.touch_lists();
    }

    /// Moves a folder the user may choose; `None` returns it to the default.
    pub fn change_storage(
        &mut self,
        kind: StorageKind,
        path: Option<String>,
        then: impl FnOnce(&mut Store) + 'static,
    ) {
        let params = StorageSetParams { kind, path };
        self.call::<StorageStatus>("storage.set", params, move |store, result| {
            match result {
                Ok(storage) => {
                    store.set_storage(storage);
                    if kind == StorageKind::Voice {
                        store.refresh_voice();
                    }
                }
                Err(error) if error.is(ErrorCode::BadRequest) => {
                    let message = store.tr("storage.unusable");
                    store.toast_error(message);
                }
                Err(error) => store.toast_error(error.message),
            }
            then(store);
        });
    }

    pub fn clear_diagnostics(&mut self, then: impl FnOnce(&mut Store) + 'static) {
        self.call::<StorageStatus>(
            "storage.clearDiagnostics",
            json!({}),
            move |store, result| {
                match result {
                    Ok(storage) => store.set_storage(storage),
                    Err(error) => store.toast_error(error.message),
                }
                then(store);
            },
        );
    }

    /// A status read that a change overtook is dropped, so the page never steps back.
    pub fn refresh_storage(&mut self) {
        if self.lists.storage_reading {
            self.lists.storage_read_again = true;
            return;
        }
        self.lists.storage_reading = true;
        let writes = self.lists.storage_writes;
        self.storage_error = None;
        self.call::<StorageStatus>("storage.status", json!({}), move |store, result| {
            store.lists.storage_reading = false;
            match result {
                Ok(storage) if store.lists.storage_writes == writes => store.set_storage(storage),
                Ok(_) => {}
                Err(error) => store.storage_error = Some(error.message),
            }
            if std::mem::take(&mut store.lists.storage_read_again) {
                store.refresh_storage();
            }
        });
    }

    // --- sidebar order --------------------------------------------------------------------------

    pub fn active_threads(&self) -> Vec<&ThreadSummary> {
        let mut list: Vec<_> = self
            .threads
            .values()
            .filter(|thread| is_active_root(thread, &self.filters, &self.unread))
            .collect();
        list.sort_by(|a, b| compare_active(a, b).then_with(|| a.id.cmp(&b.id)));
        list
    }

    /// What a sidebar out of sight would show about other threads: how many wait for the user, and
    /// the color of the worst news.
    pub fn hidden_attention(&self) -> (usize, Option<&'static str>) {
        let listed: Vec<_> = self
            .active_threads()
            .into_iter()
            .filter(|thread| !self.on_screen(&thread.id))
            .collect();
        let waiting = listed
            .iter()
            .filter(|thread| thread.status == verre_proto::ThreadStatus::AwaitingInput)
            .count();
        let dot = if waiting > 0 {
            Some("warning")
        } else if listed.iter().any(|t| thread_state::has_unseen_failure(t)) {
            Some("destructive")
        } else if listed.iter().any(|t| self.unread.contains_key(&t.id)) {
            Some("info")
        } else {
            None
        };
        (waiting, dot)
    }

    pub fn agent_disabled(&self, agent_id: &str) -> bool {
        self.ui.hide_disabled_agent_history
            && self
                .settings
                .as_ref()
                .and_then(|settings| settings.agents.get(agent_id))
                .is_some_and(|agent| !agent.enabled)
            && !self.filters.agent_ids.iter().any(|id| id == agent_id)
    }

    /// Root threads in keyboard order: the Active list first, then what the sidebar would list by
    /// recency. Backs Alt+Arrow cycling.
    pub fn keyboard_order(&self) -> Vec<&ThreadSummary> {
        let hidden = self.hidden_project_keys();
        let filters = &self.filters;
        let mut listed: Vec<_> = self
            .threads
            .values()
            .filter(|thread| {
                thread.parent.is_none()
                    && !thread_state::needs_attention(thread)
                    && !self.unread.contains_key(&thread.id)
                    && (self.ui.sidebar_scope == prefs::SidebarScope::All
                        || thread.source == ThreadSource::Verre)
                    && (filters.show_archived || !thread.archived)
                    && (filters.agent_ids.is_empty()
                        || filters.agent_ids.contains(&thread.agent_id))
                    && (filters.sources.is_empty() || filters.sources.contains(&thread.source))
                    && (!thread.internal
                        || filters.show_internal
                        || filters.sources.contains(&ThreadSource::Exec))
                    && (!thread_state::is_catalog_stub(thread) || filters.show_internal)
                    && (filters.show_hidden
                        || !hidden.contains(&path_key(thread.cwd.as_deref().unwrap_or_default())))
                    && !self.agent_disabled(&thread.agent_id)
            })
            .collect();
        listed.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut order = self.active_threads();
        order.extend(listed);
        order
    }

    /// Alt+ArrowUp/Down.
    pub fn cycle_thread(&mut self, delta: i32) {
        let order = self.keyboard_order();
        if order.is_empty() {
            return;
        }
        let len = order.len() as i32;
        let current = self
            .route
            .thread()
            .and_then(|id| order.iter().position(|thread| thread.id == id))
            .map_or(-1, |at| at as i32);
        let next = order[(current + delta).rem_euclid(len) as usize].id.clone();
        if self.route.thread() != Some(next.as_str()) {
            self.navigate(super::Route::Thread(next), false);
        }
    }

    /// The next thread with something for the user: a question, an error or an unread reply, in
    /// the order the Active list has them. Pressing again goes round.
    pub fn open_next_waiting(&mut self) {
        let waiting: Vec<String> = self
            .active_threads()
            .into_iter()
            .filter(|thread| thread_state::attention(thread) != Some(Attention::Running))
            .map(|thread| thread.id.clone())
            .collect();
        let current = self
            .route
            .thread()
            .and_then(|id| waiting.iter().position(|waiting| waiting == id));
        let next = current.map_or(0, |at| (at + 1) % waiting.len());
        if let Some(id) = waiting.get(next).filter(|_| current != Some(next)) {
            self.navigate(super::Route::Thread(id.clone()), false);
        }
    }

    /// Alt+1..9.
    pub fn jump_to_active(&mut self, index: usize) {
        if let Some(id) = self.active_threads().get(index).map(|t| t.id.clone()) {
            self.navigate(super::Route::Thread(id), false);
        }
    }

    // --- badge ----------------------------------------------------------------------------------

    pub(super) fn sync_badge(&mut self) {
        if self.device.is_none() {
            return;
        }
        let settings = self.notification_settings();
        let cleared = notify::clears_on_focus(&settings) && self.lists.badge_cleared_on_focus;
        let empty = Default::default();
        let unread = if cleared { &empty } else { &self.unread };
        let badge = notify::badge(&self.threads, unread, &settings);
        let badge = self.add_host_activity(badge, !cleared, &settings);
        let key = (
            badge.count,
            badge.tone == verre_proto::rpc::BadgeTone::Input,
        );
        if self.lists.badge_sent == Some(key) {
            return;
        }
        self.lists.badge_sent = Some(key);
        self.badge = badge;
        self.effects.push(Effect::Badge(badge));
    }

    pub(super) fn forget_badge(&mut self) {
        self.lists.badge_sent = None;
    }
}

fn merge_settings(device: &Value, mut host: Value) -> Option<verre_proto::rpc::Settings> {
    let fields = host.as_object_mut()?;
    for key in DEVICE_SETTINGS {
        match device.get(key) {
            Some(value) => fields.insert(key.to_owned(), value.clone()),
            None => fields.remove(key),
        };
    }
    serde_json::from_value(host).ok()
}

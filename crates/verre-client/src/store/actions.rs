//! Navigation, drawers and the actions on threads, side questions, Git and voice.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{json, Value};
use verre_proto::{
    rpc::{
        ErrorCode, GitStatusResult, NotificationSettings, OpenTarget, OptionsResult,
        RewindFilesResult, ThreadOpenResult, ThreadResult, ThreadSideQuestionResult, VoiceStatus,
        WorktreesResult,
    },
    AgentCapabilities, ContentBlock, SideAnswer,
};

use super::{
    DetachPrompt, DetachReason, OptionThen, RightDrawer, Route, Store, ToastKind, Undo,
    VoiceProgress,
};
use crate::{
    notify::{self, Badge},
    transport::RequestError,
};

/// A side question without an answer. The core keeps the answered ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideQuestion {
    pub id: u64,
    pub question: String,
    /// `None` while the agent is answering.
    pub error: Option<String>,
}

#[derive(Default)]
pub(super) struct Inflight {
    /// Folders whose Git status is being read, and whether to read it once more after that.
    git: HashMap<String, bool>,
    worktrees: HashSet<String>,
    side_ids: u64,
    /// What waits on other hosts: (awaiting input, unread) per host.
    hosts: BTreeMap<String, (u32, u32)>,
    /// Half-filled question cards, per thread and request.
    questions: HashMap<(String, String), Value>,
}

impl Store {
    // --- navigation -----------------------------------------------------------------------------

    pub fn navigate(&mut self, route: Route, replace: bool) {
        let route = match route {
            Route::Empty => self.take_beside().unwrap_or_default(),
            route => route,
        };
        self.settle_panes(&route);
        if replace {
            if let Some(current) = self.history.get_mut(self.history_index) {
                *current = route.clone();
            }
        } else if self.route != route {
            self.history.truncate(self.history_index + 1);
            self.history.push(route.clone());
            self.history_index = self.history.len() - 1;
        }
        self.apply_route(route);
    }

    fn apply_route(&mut self, route: Route) {
        let child_drawer = matches!(
            self.right_drawer,
            Some(RightDrawer::Child { .. } | RightDrawer::Children { .. } | RightDrawer::Side)
        );
        let same_place = std::mem::discriminant(&self.route) == std::mem::discriminant(&route)
            && (self.route.thread().is_none() || self.route.thread() == route.thread());
        if child_drawer && !same_place {
            self.right_drawer = None;
        }
        if self
            .find
            .as_ref()
            .is_some_and(|find| route.thread() != Some(find.thread_id.as_str()))
        {
            self.find = None;
        }
        let changed = self.route != route;
        self.route = route;
        self.drop_kept_unread();
        if changed {
            self.remember_route();
        }
        if let Some(id) = self.route.thread().map(str::to_owned) {
            self.clear_unread(&id);
        }
        self.read_on_screen();
        self.touch_lists();
    }

    pub fn can_go_back(&self) -> bool {
        self.history_index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_index + 1 < self.history.len()
    }

    pub fn go_back(&mut self) -> bool {
        if !self.can_go_back() {
            return false;
        }
        self.history_index -= 1;
        let route = self.history[self.history_index].clone();
        self.settle_panes(&route);
        self.apply_route(route);
        true
    }

    pub fn go_forward(&mut self) -> bool {
        if !self.can_go_forward() {
            return false;
        }
        self.history_index += 1;
        let route = self.history[self.history_index].clone();
        self.settle_panes(&route);
        self.apply_route(route);
        true
    }

    // --- drawers --------------------------------------------------------------------------------

    pub fn open_drawer(&mut self, drawer: RightDrawer) {
        if let RightDrawer::Children { parent } = &drawer {
            let parent = parent.clone();
            self.load_children(&parent);
        }
        if matches!(drawer, RightDrawer::Preview { .. }) {
            self.preview_asks += 1;
        }
        self.right_drawer = Some(drawer);
        self.touch();
    }

    /// Shows a file; `follow` keeps the document its link is in to go back to.
    pub fn open_preview(
        &mut self,
        cwd: String,
        path: String,
        line: Option<u32>,
        thread: Option<String>,
        follow: bool,
    ) {
        let from = self
            .right_drawer
            .take_if(|shown| follow && matches!(shown, RightDrawer::Preview { .. }))
            .map(Box::new);
        self.open_drawer(RightDrawer::Preview {
            cwd,
            path,
            line,
            thread,
            from,
        });
    }

    pub fn preview_back(&mut self) {
        if let Some(RightDrawer::Preview {
            from: Some(from), ..
        }) = self.right_drawer.take()
        {
            self.open_drawer(*from);
        }
    }

    pub fn close_drawer(&mut self) {
        self.right_drawer = None;
        self.touch();
    }

    pub fn toggle_drawer(&mut self, drawer: RightDrawer) {
        let open = self.right_drawer.as_ref().is_some_and(|current| {
            std::mem::discriminant(current) == std::mem::discriminant(&drawer)
        });
        if open {
            self.close_drawer();
        } else {
            self.open_drawer(drawer);
        }
    }

    // --- thread actions -------------------------------------------------------------------------

    /// Optimistic; calls back with whether the agent now shows the value.
    pub fn set_option(
        &mut self,
        thread_id: &str,
        option_id: &str,
        value: &str,
        then: impl FnOnce(&mut Store, bool) + 'static,
    ) {
        self.change_option(thread_id, option_id, value, false, Box::new(then));
    }

    fn change_option(
        &mut self,
        thread_id: &str,
        option_id: &str,
        value: &str,
        allow_background_release: bool,
        then: OptionThen,
    ) {
        if let Some(thread) = self.open.get_mut(thread_id) {
            for option in &mut thread.options {
                if option.id == option_id {
                    option.current_value = value.to_owned();
                }
            }
            thread.options_revision += 1;
            thread.revision += 1;
        }
        let submitted = self.open.get(thread_id).map(|t| t.options_revision);
        let mut params = json!({"threadId": thread_id, "optionId": option_id, "value": value});
        if allow_background_release {
            params["allowBackgroundRelease"] = true.into();
        }
        let (thread_id, option_id, value) =
            (thread_id.to_owned(), option_id.to_owned(), value.to_owned());
        self.call::<OptionsResult>("threads.setOption", params, move |store, result| {
            let unchanged = store.open.get(&thread_id).map(|t| t.options_revision) == submitted;
            match result {
                Ok(result) => {
                    let shown = result
                        .options
                        .iter()
                        .any(|option| option.id == option_id && option.current_value == value);
                    if let Some(thread) = store.open.get_mut(&thread_id).filter(|_| unchanged) {
                        thread.options = result.options;
                        thread.options_revision += 1;
                        thread.revision += 1;
                    }
                    then(store, shown);
                }
                Err(error) => {
                    if unchanged && store.open.contains_key(&thread_id) {
                        store.open_thread(&thread_id, true);
                    }
                    if !allow_background_release && error.is(ErrorCode::BackgroundWork) {
                        store.detach_prompt = Some(DetachPrompt {
                            thread_id,
                            reason: DetachReason::Reload(option_id, value),
                        });
                        store.detach_then = Some(then);
                    } else {
                        store.toast_error(error.message);
                        then(store, false);
                    }
                }
            }
        });
    }

    /// Whether the thread's tool approvals can be allowed without asking.
    pub fn can_auto_allow(&self, thread: &verre_proto::ThreadSummary) -> bool {
        !thread.archived
            && (thread.live || thread.resumable)
            && self
                .agents
                .iter()
                .any(|agent| agent.id == thread.agent_id && agent.capabilities.auto_allow)
    }

    /// `patch` holds `title`, `archived`, `pinned`, `autoDeny` or `autoAllow`.
    pub fn update_thread(
        &mut self,
        thread_id: &str,
        patch: Value,
        then: impl FnOnce(&mut Store, bool) + 'static,
    ) {
        let mut params = patch;
        params["threadId"] = thread_id.into();
        self.call::<ThreadResult>("threads.update", params, move |store, result| {
            let ok = match result {
                Ok(result) => {
                    store.merge_summaries(vec![result.thread]);
                    true
                }
                Err(error) => {
                    store.toast_error(error.message);
                    false
                }
            };
            then(store, ok);
        });
    }

    /// Permanently deletes the session through its agent's own interface.
    pub fn delete_thread(
        &mut self,
        thread_id: &str,
        child_ids: Vec<String>,
        then: impl FnOnce(&mut Store, bool) + 'static,
    ) {
        let params = json!({"threadId": thread_id, "childIds": child_ids});
        let thread_id = thread_id.to_owned();
        self.call::<Value>("threads.delete", params, move |store, result| {
            if let Err(error) = result {
                store.toast_error(error.message);
                return then(store, false);
            }
            store.forget_beside(&thread_id);
            if store.route.thread() == Some(thread_id.as_str()) {
                store.navigate(Route::Empty, true);
            }
            then(store, true);
        });
    }

    pub fn acknowledge_failure(&mut self, thread_id: &str, failure_id: &str) {
        let params = json!({"threadId": thread_id, "failureId": failure_id});
        let (thread_id, failure_id) = (thread_id.to_owned(), failure_id.to_owned());
        self.call::<ThreadResult>(
            "threads.acknowledgeFailure",
            params,
            move |store, result| match result {
                Ok(result) => {
                    let current = store
                        .threads
                        .get(&thread_id)
                        .or_else(|| store.open.get(&thread_id).map(|o| &o.summary))
                        .and_then(|t| t.unseen_failure_id.clone());
                    if current.as_deref() == Some(failure_id.as_str()) {
                        store.merge_summaries(vec![result.thread]);
                    }
                }
                Err(error) => store.toast_error(error.message),
            },
        );
    }

    pub fn attach(&mut self, thread_id: &str) {
        if !self.attaching.insert(thread_id.to_owned()) {
            return;
        }
        let id = thread_id.to_owned();
        self.call::<Value>(
            "threads.attach",
            json!({ "threadId": thread_id }),
            move |store, result| {
                store.attaching.remove(&id);
                match result {
                    Ok(_) => store.toast_info(store.tr("thread.attached")),
                    Err(error) => store.toast_error(error.message),
                }
            },
        );
    }

    /// Without `force`, a thread with background work asks first.
    pub fn detach(
        &mut self,
        thread_id: &str,
        force: bool,
        then: impl FnOnce(&mut Store, bool) + 'static,
    ) {
        let mut params = json!({ "threadId": thread_id });
        if force {
            params["force"] = true.into();
        }
        let thread_id = thread_id.to_owned();
        self.call::<Value>(
            "threads.detach",
            params,
            move |store, result| match result {
                Ok(_) => then(store, true),
                Err(error) => {
                    if !force && error.is(ErrorCode::BackgroundWork) {
                        store.detach_prompt = Some(DetachPrompt {
                            thread_id,
                            reason: DetachReason::Background(error.message),
                        });
                    } else {
                        store.toast_error(error.message);
                    }
                    then(store, false);
                }
            },
        );
    }

    /// Whether releasing the thread's process ends its conversation: the agent cannot resume it.
    pub fn release_ends_conversation(&self, thread_id: &str) -> bool {
        let summary = self
            .threads
            .get(thread_id)
            .or_else(|| self.open.get(thread_id).map(|open| &open.summary));
        summary.is_some_and(|summary| {
            self.agents
                .iter()
                .any(|agent| agent.id == summary.agent_id && !agent.capabilities.resume)
        })
    }

    /// The user's own release, which asks first when the agent cannot resume what it lets go of.
    pub fn request_release(&mut self, thread_id: &str) {
        if self.release_ends_conversation(thread_id) {
            self.detach_prompt = Some(DetachPrompt {
                thread_id: thread_id.to_owned(),
                reason: DetachReason::Final,
            });
            self.touch();
        } else {
            self.release_thread(thread_id, false);
        }
    }

    /// Releases the thread's process and says what that means for the conversation.
    pub fn release_thread(&mut self, thread_id: &str, force: bool) {
        let ends = self.release_ends_conversation(thread_id);
        self.detach(thread_id, force, move |store, released| {
            if released {
                let message = store.tr(if ends {
                    "thread.detachedFinal"
                } else {
                    "thread.detached"
                });
                store.toast_info(message);
            }
        });
    }
    pub fn dismiss_detach_prompt(&mut self) {
        self.detach_prompt = None;
        self.touch();
        if let Some(then) = self.detach_then.take() {
            then(self, false);
        }
    }

    /// Does what the user was asked about.
    pub fn confirm_detach_prompt(&mut self) {
        let Some(DetachPrompt { thread_id, reason }) = self.detach_prompt.take() else {
            return;
        };
        let then = self.detach_then.take();
        match (reason, then) {
            (DetachReason::Background(_) | DetachReason::Stuck, _) => {
                self.release_thread(&thread_id, true);
            }
            (DetachReason::Final, _) => self.release_thread(&thread_id, false),
            (DetachReason::Reload(option_id, value), Some(then)) => {
                self.change_option(&thread_id, &option_id, &value, true, then);
            }
            (DetachReason::Settings { patch, .. }, Some(then)) => {
                self.apply_settings(patch, true, then);
            }
            (DetachReason::Reload(..) | DetachReason::Settings { .. }, None) => {}
        }
    }

    pub fn fork_thread(
        &mut self,
        thread_id: &str,
        turn_id: Option<&str>,
        draft: Option<Vec<ContentBlock>>,
        then: impl FnOnce(&mut Store, Option<bool>) + 'static,
    ) {
        if self.forking.contains_key(thread_id) {
            return then(self, None);
        }
        self.forking
            .insert(thread_id.to_owned(), turn_id.map(str::to_owned));
        self.touch();
        let mut params = json!({ "threadId": thread_id });
        if let Some(turn) = turn_id {
            params["turnId"] = turn.into();
        }
        let from = thread_id.to_owned();
        let route = self.route.clone();
        let typed = self.drafts.get(thread_id).map(|draft| draft.text.clone());
        self.call::<ThreadResult>("threads.fork", params, move |store, result| {
            store.forking.remove(&from);
            match result {
                Ok(result) => {
                    let id = result.thread.id.clone();
                    store.threads.insert(id.clone(), result.thread);
                    let restored = draft.is_none_or(|draft| store.restore_draft(&id, &draft));
                    let now = store.drafts.get(&from).map(|draft| &draft.text);
                    // A user who has gone elsewhere or is typing here is not taken away from it.
                    if store.route == route && now == typed.as_ref() {
                        store.navigate(Route::Thread(id), false);
                    } else {
                        let text = store.tr("thread.forkReady").to_owned();
                        store.toast_action(ToastKind::Info, text, Undo::OpenBranch(id));
                    }
                    then(store, Some(restored));
                }
                Err(error) => {
                    store.toast_error(error.message);
                    then(store, None);
                }
            }
        });
    }

    /// Rolls the conversation back to before a turn, restoring that message to the composer.
    /// Calls back with (keep the draft, all images restored, refused for background work).
    pub fn rollback_thread(
        &mut self,
        thread_id: &str,
        before_turn: &str,
        last_seen_user_message: &str,
        content: &[ContentBlock],
        allow_background_release: bool,
        then: impl FnOnce(&mut Store, bool, bool, bool) + 'static,
    ) {
        let previous = self.drafts.get(thread_id).cloned().unwrap_or_default();
        let attempt = self.take_attempt(thread_id);
        let unconfirmed = self.unconfirmed_drafts.contains(thread_id);
        let restored = self.restore_draft(thread_id, content);
        let preserved = self.drafts.get(thread_id).cloned();
        let mut params = json!({
            "threadId": thread_id,
            "beforeTurnId": before_turn,
            "lastSeenUserMessageId": last_seen_user_message,
        });
        if allow_background_release {
            params["allowBackgroundRelease"] = true.into();
        }
        let thread_id = thread_id.to_owned();
        self.call::<ThreadOpenResult>(
            "threads.rollback",
            params,
            move |store, result| match result {
                Ok(result) => {
                    let cwd = result.thread.cwd.clone();
                    store.apply_snapshot(&thread_id, result);
                    if let Some(cwd) = cwd {
                        store.refresh_git_status(&cwd);
                    }
                    then(store, true, restored, false);
                }
                Err(error) => {
                    let background = error.is(ErrorCode::BackgroundWork);
                    if !background {
                        store.toast_error(error.message.clone());
                    }
                    let rejected = matches!(
                        error.code,
                        Some(
                            ErrorCode::BadRequest
                                | ErrorCode::Busy
                                | ErrorCode::BackgroundWork
                                | ErrorCode::NotFound
                                | ErrorCode::NotResumable
                                | ErrorCode::AuthRequired
                                | ErrorCode::Unauthorized
                        )
                    );
                    if rejected && store.drafts.get(&thread_id).cloned() == preserved {
                        store.update_draft(&thread_id, |draft| *draft = previous);
                        if let Some(attempt) = attempt {
                            store.restore_attempt(&thread_id, attempt);
                        }
                        if unconfirmed {
                            store.unconfirmed_drafts.insert(thread_id.clone());
                        }
                    }
                    then(store, !rejected, restored, background);
                }
            },
        );
    }

    pub fn rewind_files(
        &mut self,
        thread_id: &str,
        user_message_id: &str,
        dry_run: bool,
        then: impl FnOnce(&mut Store, Result<RewindFilesResult, RequestError>) + 'static,
    ) {
        let params =
            json!({"threadId": thread_id, "userMessageId": user_message_id, "dryRun": dry_run});
        let cwd = self
            .open
            .get(thread_id)
            .and_then(|t| t.summary.cwd.clone())
            .or_else(|| self.threads.get(thread_id).and_then(|t| t.cwd.clone()));
        self.call::<RewindFilesResult>("threads.rewindFiles", params, move |store, result| {
            if !dry_run && result.as_ref().is_ok_and(|r| r.can_rewind) {
                if let Some(cwd) = &cwd {
                    store.refresh_git_status(cwd);
                }
            }
            then(store, result);
        });
    }

    /// Opens a folder.
    pub fn open_external(&mut self, cwd: &str, target: OpenTarget) {
        self.open_in(cwd, target, None, None, None);
    }

    /// Opens a file. `thread` is the one whose text names it.
    pub fn open_file(
        &mut self,
        cwd: &str,
        target: OpenTarget,
        path: &str,
        line: Option<u32>,
        thread: Option<&str>,
    ) {
        self.open_in(cwd, target, Some(path), line, thread);
    }

    fn open_in(
        &mut self,
        cwd: &str,
        target: OpenTarget,
        path: Option<&str>,
        line: Option<u32>,
        thread: Option<&str>,
    ) {
        let mut params = json!({"cwd": cwd, "target": target});
        if let Some(thread) = thread {
            params["threadId"] = thread.into();
        }
        if let Some(path) = path {
            params["path"] = path.into();
        }
        if let Some(line) = line {
            params["line"] = line.into();
        }
        let copy = path.unwrap_or(cwd).to_owned();
        let label = match path {
            Some(_) => "common.copy",
            None => "open.copyPath",
        };
        self.call::<Value>("workspace.openExternal", params, move |store, result| {
            let Err(error) = result else { return };
            if error.is(ErrorCode::NoOpener) || error.is(ErrorCode::NoTerminal) {
                let copy = Undo::Copy { text: copy, label };
                store.toast_action(ToastKind::Error, error.message, copy);
            } else {
                store.toast_error(error.message);
            }
        });
    }

    /// What a thread's history may be edited or branched with right now: nothing while it runs,
    /// has queued messages, or its agent cannot be used.
    pub fn history_capabilities(&self, thread_id: &str) -> Option<&AgentCapabilities> {
        let summary = self
            .threads
            .get(thread_id)
            .or_else(|| self.open.get(thread_id).map(|o| &o.summary))?;
        let queued = self
            .open
            .get(thread_id)
            .is_some_and(|o| !o.queue.is_empty());
        let busy = crate::thread_state::is_busy(summary.status);
        let disabled = self
            .settings
            .as_ref()
            .and_then(|s| s.agents.get(&summary.agent_id))
            .is_some_and(|agent| !agent.enabled);
        if !summary.resumable || busy || queued || disabled {
            return None;
        }
        self.agents
            .iter()
            .find(|a| a.id == summary.agent_id && a.installed && a.error.is_none())
            .map(|agent| &agent.capabilities)
    }

    // --- side questions -------------------------------------------------------------------------

    /// Whether a thread takes side questions right now.
    pub fn can_ask_side(&self, thread_id: &str) -> bool {
        self.threads
            .get(thread_id)
            .or_else(|| self.open.get(thread_id).map(|o| &o.summary))
            .is_some_and(|summary| {
                summary.resumable
                    && self
                        .agents
                        .iter()
                        .any(|a| a.id == summary.agent_id && a.capabilities.side_question)
            })
    }

    pub fn set_side_draft(&mut self, thread_id: &str, text: String) {
        if text.is_empty() {
            self.side_drafts.remove(thread_id);
        } else {
            self.side_drafts.insert(thread_id.to_owned(), text);
        }
        self.touch();
    }

    /// Adds a quote to the end of the side question box and opens the side panel.
    pub fn quote_aside(&mut self, thread_id: &str, quote: &str) {
        let current = self
            .side_drafts
            .get(thread_id)
            .map(String::as_str)
            .unwrap_or_default();
        let (text, _) = crate::quote::insert_block(current, current.len(), current.len(), quote);
        self.side_drafts.insert(thread_id.to_owned(), text);
        self.open_drawer(RightDrawer::Side);
    }

    pub fn ask_side(&mut self, thread_id: &str, question: &str) -> bool {
        let entries = self.side_questions.entry(thread_id.to_owned()).or_default();
        if entries.iter().any(|entry| entry.error.is_none()) {
            return false;
        }
        entries.retain(|entry| entry.question != question);
        entries.drain(..entries.len().saturating_sub(19));
        self.actions.side_ids += 1;
        let id = self.actions.side_ids;
        entries.push(SideQuestion {
            id,
            question: question.to_owned(),
            error: None,
        });
        let params = json!({"threadId": thread_id, "question": question});
        let (thread_id, question) = (thread_id.to_owned(), question.to_owned());
        self.call::<ThreadSideQuestionResult>(
            "threads.sideQuestion",
            params,
            move |store, result| {
                let timeout = store.tr("side.timeout");
                if let Some(list) = store.side_questions.get_mut(&thread_id) {
                    match &result {
                        Ok(_) => list.retain(|entry| entry.id != id),
                        Err(error) => {
                            if let Some(entry) = list.iter_mut().find(|entry| entry.id == id) {
                                entry.error = Some(if error.message.contains("sample timed out") {
                                    timeout.to_owned()
                                } else {
                                    error.message.clone()
                                });
                                store
                                    .side_drafts
                                    .entry(thread_id.clone())
                                    .or_insert_with(|| question.clone());
                            }
                        }
                    }
                }
                let now = store.now();
                if let (Ok(result), Some(thread)) = (result, store.open.get_mut(&thread_id)) {
                    // The core reports the answer it kept just before this. Older ones keep none.
                    let known = thread
                        .side_answers
                        .iter()
                        .any(|side| side.question == question && side.answer == result.answer);
                    if !known {
                        thread.side_answers.push(SideAnswer {
                            id: format!("local:{id}"),
                            ts: now,
                            question,
                            answer: result.answer,
                        });
                        thread.revision += 1;
                    }
                }
            },
        );
        self.touch();
        true
    }

    pub fn clear_side(&mut self, thread_id: &str) {
        self.side_questions.remove(thread_id);
        self.touch();
        if self
            .open
            .get(thread_id)
            .is_none_or(|t| t.side_answers.is_empty())
        {
            return;
        }
        let id = thread_id.to_owned();
        self.call::<Value>(
            "threads.clearSideAnswers",
            json!({ "threadId": thread_id }),
            move |store, result| match result {
                Ok(_) => {
                    if let Some(thread) = store.open.get_mut(&id) {
                        thread.side_answers.clear();
                        thread.revision += 1;
                    }
                }
                Err(error) => store.toast_error(error.message),
            },
        );
    }

    // --- question cards -------------------------------------------------------------------------

    /// Half-filled answers survive switching threads until the question is settled.
    pub fn question_progress(&self, thread_id: &str, request_id: &str) -> Option<&Value> {
        self.actions
            .questions
            .get(&(thread_id.to_owned(), request_id.to_owned()))
    }

    pub fn save_question_progress(&mut self, thread_id: &str, request_id: &str, value: Value) {
        const KEPT: usize = 20;
        let questions = &mut self.actions.questions;
        if questions.len() >= KEPT {
            if let Some(oldest) = questions.keys().next().cloned() {
                questions.remove(&oldest);
            }
        }
        questions.insert((thread_id.to_owned(), request_id.to_owned()), value);
    }

    pub(super) fn forget_question_progress(&mut self, thread_id: &str, request_id: &str) {
        self.actions
            .questions
            .remove(&(thread_id.to_owned(), request_id.to_owned()));
    }

    // --- Git ------------------------------------------------------------------------------------

    pub fn git_status_loading(&self, cwd: &str) -> bool {
        self.actions.git.contains_key(cwd)
    }

    /// A call during a read asks for another one after it, as that read may have missed the change.
    pub fn refresh_git_status(&mut self, cwd: &str) {
        if let Some(again) = self.actions.git.get_mut(cwd) {
            *again = true;
            return;
        }
        self.actions.git.insert(cwd.to_owned(), false);
        let cwd = cwd.to_owned();
        self.call::<GitStatusResult>(
            "workspace.gitStatus",
            json!({ "cwd": cwd }),
            move |store, result| {
                let again = store.actions.git.remove(&cwd) == Some(true);
                store.git_reads += 1;
                match result {
                    Ok(status) => {
                        store.git_status_errors.remove(&cwd);
                        store.git_status.insert(cwd.clone(), status);
                    }
                    Err(error) => {
                        store.git_status_errors.insert(cwd.clone(), error.message);
                    }
                }
                if again {
                    store.refresh_git_status(&cwd);
                }
            },
        );
    }

    pub fn refresh_worktrees(&mut self, cwd: &str) {
        if !self.actions.worktrees.insert(cwd.to_owned()) {
            return;
        }
        let cwd = cwd.to_owned();
        self.call::<WorktreesResult>(
            "workspace.worktrees",
            json!({ "cwd": cwd }),
            move |store, result| {
                store.actions.worktrees.remove(&cwd);
                if let Ok(worktrees) = result {
                    store.worktrees.insert(cwd, worktrees);
                    store.touch_lists();
                }
            },
        );
    }

    // --- voice ----------------------------------------------------------------------------------

    pub fn refresh_voice(&mut self) {
        self.call::<VoiceStatus>("voice.status", json!({}), |store, result| {
            if let Ok(voice) = result {
                store.voice = Some(voice);
            }
        });
    }

    /// A model downloaded on purpose becomes the active one.
    pub fn install_voice(&mut self, model_id: Option<String>) {
        self.voice_progress = Some(VoiceProgress {
            stage: "downloading_runtime".into(),
            downloaded_bytes: 0,
            total_bytes: 1,
            done: false,
            error: None,
        });
        let params = match &model_id {
            Some(id) => json!({ "modelId": id }),
            None => json!({}),
        };
        self.call::<VoiceStatus>("voice.install", params, move |store, result| {
            store.voice_progress = None;
            match result {
                Ok(voice) => {
                    let use_it = model_id
                        .filter(|id| id != "cleanup-qwen3-4b" && voice.active_model_id != *id);
                    store.voice = Some(voice);
                    if let Some(id) = use_it {
                        store.use_voice_model(&id);
                    }
                }
                Err(error) => {
                    store.toast_error(error.message);
                    store.refresh_voice();
                }
            }
        });
        self.touch();
    }

    pub fn uninstall_voice(&mut self, model_id: Option<String>) {
        let params = match model_id {
            Some(id) => json!({ "modelId": id }),
            None => json!({}),
        };
        self.call::<VoiceStatus>("voice.uninstall", params, |store, result| match result {
            Ok(voice) => {
                store.voice = Some(voice);
                store.voice_progress = None;
            }
            Err(error) => store.toast_error(error.message),
        });
    }

    pub fn use_voice_model(&mut self, model_id: &str) {
        self.update_settings(json!({"voice": {"modelId": model_id}}), |store, ok| {
            if ok {
                store.refresh_voice();
            }
        });
    }

    // --- other hosts ----------------------------------------------------------------------------

    pub fn set_host_activity(&mut self, host: &str, activity: Option<(u32, u32)>) {
        let changed = match activity {
            Some(activity) => {
                self.actions.hosts.insert(host.to_owned(), activity) != Some(activity)
            }
            None => self.actions.hosts.remove(host).is_some(),
        };
        if changed {
            self.forget_badge();
            self.touch();
        }
    }

    pub fn host_activity(&self, host: &str) -> (u32, u32) {
        self.actions.hosts.get(host).copied().unwrap_or_default()
    }

    pub(super) fn add_host_activity(
        &self,
        badge: Badge,
        count_unread: bool,
        settings: &NotificationSettings,
    ) -> Badge {
        self.actions
            .hosts
            .values()
            .fold(badge, |badge, (awaiting, unread)| {
                let unread = if count_unread { *unread } else { 0 };
                notify::add_hosts(badge, *awaiting, unread, settings)
            })
    }
}

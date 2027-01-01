//! Drafts, attachments and their storage, and messages on their way to an agent.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use serde_json::{json, Map, Value};
use verre_proto::{
    rpc::{ErrorCode, ThreadCancelSendResult, ThreadQueueCancelResult, ThreadResult},
    ContentBlock, RequestResolution, ThreadStatus,
};

use super::{
    Bytes, DetachPrompt, DetachReason, Effect, FilePath, Route, Stop, Store, Timer, STOP_PATIENCE,
};
use crate::{
    drafts::{self, Attachment, Draft, SendAttempt},
    format::{basename, path_key},
    transport::RequestError,
};

/// How long a delivered message waits for the thread to show it.
const DELIVERED_MS: i64 = 5_000;
const ATTEMPT_PREFIX: &str = "verre-attachment:";

/// Why the composer warns about a draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftNotice {
    NotKept,
    ImagesLost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Uploading,
    Requested,
    /// Stays until the agent reports it as part of the thread.
    Delivered,
}

/// A message that left the composer and has not reached its agent yet.
/// After this long of starting an agent, the message explains what may be holding it.
pub const SLOW_START_MS: i64 = 10_000;

impl Outgoing {
    pub fn slow(&self, now: i64) -> bool {
        self.starting && now - self.since > SLOW_START_MS
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outgoing {
    pub id: String,
    pub draft: Draft,
    pub since: i64,
    pub stage: Stage,
    /// The agent has to start first.
    pub starting: bool,
    /// The last user message before this one (-1 for none), or `None` when a running turn or the
    /// queue takes it.
    pub after: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SendKind {
    Thread,
    Start {
        agent_id: String,
        cwd: String,
        options: std::collections::BTreeMap<String, String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachmentSource {
    Bytes(Bytes),
    Path(FilePath),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadError {
    TooLarge,
    NotImage,
    /// The core no longer has the image.
    Gone,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uploaded {
    pub reference: String,
    pub mime_type: String,
    pub size: u64,
}

struct Waiting {
    key: String,
    id: String,
    kind: SendKind,
    running: bool,
    uploads: HashSet<u64>,
}

#[derive(Default)]
struct HostRecovery {
    thread_id: Option<String>,
    drafts: Map<String, Value>,
}

impl HostRecovery {
    fn parse(value: &Value) -> Option<Self> {
        let record = value.as_object()?;
        Some(Self {
            thread_id: record
                .get("threadId")
                .and_then(Value::as_str)
                .filter(|id| !id.trim().is_empty())
                .map(str::to_owned),
            drafts: record
                .get("drafts")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
        })
    }

    fn to_value(&self) -> Value {
        json!({"threadId": self.thread_id, "drafts": self.drafts})
    }
}

/// The recovery file: this computer's part, and one per saved host.
#[derive(Default)]
struct Recovery {
    own: HostRecovery,
    hosts: Map<String, Value>,
}

type Waiter = Box<dyn FnOnce(&mut Store)>;

#[derive(Default)]
pub(super) struct Compose {
    attempts: HashMap<String, SendAttempt>,
    /// Restored drafts of threads that may have ended with the last run, with their folders.
    ending: HashMap<String, String>,
    /// Attempts the core confirmed it did not hand to the agent.
    taken_back: HashSet<String>,
    waiting: Vec<Waiting>,
    sources: HashMap<u64, AttachmentSource>,
    uploading: HashSet<u64>,
    previews: HashSet<u64>,
    /// Attachments drafts held at the last settle, with their core ids.
    held: HashMap<u64, Option<String>>,
    attachment_ids: u64,
    taking_back: HashMap<(String, String), Vec<Waiter>>,
    recovery: Recovery,
    /// The launch thread, opened once the hidden window is looked at.
    deferred_resume: Option<String>,
}

impl Compose {
    pub(super) fn forget_attempt(&mut self, key: &str) {
        self.attempts.remove(key);
    }
}

impl Store {
    pub(super) fn take_attempt(&self, key: &str) -> Option<SendAttempt> {
        self.compose.attempts.get(key).cloned()
    }

    pub(super) fn restore_attempt(&mut self, key: &str, attempt: SendAttempt) {
        self.compose.attempts.insert(key.to_owned(), attempt);
        self.persist_drafts(key, None, &[]);
    }
}

pub fn new_draft_key(cwd: Option<&str>) -> String {
    let path = path_key(cwd.unwrap_or_default());
    if path.is_empty() {
        "new".into()
    } else {
        format!("new/{path}")
    }
}

fn random_id() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos());
        bytes.copy_from_slice(&nanos.to_le_bytes());
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A draft restored under the old `new` key belongs to the folder its receipt names.
fn pending_key(key: &str, pending: Option<&SendAttempt>) -> String {
    let folder = pending.filter(|_| key == "new").and_then(|pending| {
        let target: Value = serde_json::from_str(&pending.target).ok()?;
        target.get(1)?.as_str().map(str::to_owned)
    });
    match folder {
        Some(folder) => new_draft_key(Some(&folder)),
        None => key.to_owned(),
    }
}

impl Store {
    // --- recovery -------------------------------------------------------------------------------

    pub(super) fn restore_recovery(&mut self, value: Option<Value>) {
        if let Some(value) = value {
            if let Some(own) = HostRecovery::parse(&value) {
                let hosts = value
                    .get("hosts")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                self.compose.recovery = Recovery { own, hosts };
            }
        }
        let thread = self.host_recovery().thread_id;
        if let Some(thread) = thread {
            if self.visible {
                self.opening.resumed = Some(thread.clone());
                self.route = Route::Thread(thread);
            } else {
                self.compose.deferred_resume = Some(thread);
            }
        }
    }

    fn host_recovery(&self) -> HostRecovery {
        match &self.host {
            None => HostRecovery {
                thread_id: self.compose.recovery.own.thread_id.clone(),
                drafts: self.compose.recovery.own.drafts.clone(),
            },
            Some(host) => self
                .compose
                .recovery
                .hosts
                .get(host)
                .and_then(HostRecovery::parse)
                .unwrap_or_default(),
        }
    }

    fn set_host_recovery(&mut self, recovery: HostRecovery) {
        match &self.host {
            None => self.compose.recovery.own = recovery,
            Some(host) => {
                self.compose
                    .recovery
                    .hosts
                    .insert(host.clone(), recovery.to_value());
            }
        }
    }

    fn recovery_value(&self) -> Value {
        let mut value = self.compose.recovery.own.to_value();
        value["hosts"] = Value::Object(self.compose.recovery.hosts.clone());
        value
    }

    pub(super) fn write_recovery_now(&mut self) {
        self.timers.retain(|(_, timer)| *timer != Timer::Recovery);
        let value = self.recovery_value();
        self.effects.push(Effect::WriteRecovery(value));
    }

    pub fn drafts_written(&mut self, error: Option<String>) {
        if self.drafts_unsaved != error {
            self.drafts_unsaved = error;
            self.touch();
        }
    }

    /// Whether quitting now would lose something typed.
    pub fn would_lose_drafts(&self) -> bool {
        self.drafts_unsaved.is_some() && !self.drafts.is_empty()
    }

    fn write_recovery(&mut self, immediate: bool) {
        if immediate {
            self.write_recovery_now();
        } else {
            self.schedule(350, Timer::Recovery);
        }
    }

    /// Writes what is pending, for example when the window loses focus or closes.
    pub fn flush(&mut self) {
        if self
            .timers
            .iter()
            .any(|(_, timer)| *timer == Timer::Recovery)
        {
            self.write_recovery_now();
        }
        self.flush_prefs();
    }

    pub(super) fn prune_recovery_hosts(&mut self) {
        let known: HashSet<&str> = self.hosts.iter().map(|host| host.id.as_str()).collect();
        let before = self.compose.recovery.hosts.len();
        self.compose
            .recovery
            .hosts
            .retain(|id, _| known.contains(id.as_str()));
        if before != self.compose.recovery.hosts.len() {
            self.write_recovery(false);
        }
    }

    pub(super) fn remember_route(&mut self) {
        self.compose.deferred_resume = None;
        if matches!(self.route, Route::Settings(_)) {
            return;
        }
        let thread = self.route.thread().map(str::to_owned);
        if self.opening.resumed != thread {
            self.opening.resumed = None;
        }
        let mut recovery = self.host_recovery();
        if recovery.thread_id != thread {
            recovery.thread_id = thread;
            self.set_host_recovery(recovery);
            self.write_recovery_now();
        }
    }

    pub(super) fn resume_deferred(&mut self) {
        let Some(thread) = self.compose.deferred_resume.take() else {
            return;
        };
        if self.route == Route::Empty {
            self.opening.resumed = Some(thread.clone());
            self.navigate(Route::Thread(thread), true);
        }
    }

    /// Forgets the remembered thread after its view gave up opening it.
    pub fn clear_resumed_thread(&mut self, thread_id: &str) {
        if self.opening.resumed.as_deref() == Some(thread_id) {
            self.opening.resumed = None;
        }
        let mut recovery = self.host_recovery();
        if recovery.thread_id.as_deref() == Some(thread_id) {
            recovery.thread_id = None;
            self.set_host_recovery(recovery);
            self.write_recovery_now();
        }
    }

    // --- draft storage --------------------------------------------------------------------------

    fn next_attachment_id(&mut self) -> u64 {
        self.compose.attachment_ids += 1;
        self.compose.attachment_ids
    }

    pub(super) fn restore_drafts(&mut self) {
        let recovery = self.host_recovery();
        let mut total = 2;
        let mut count = 0;
        for (stored_key, entry) in recovery.drafts {
            if count >= drafts::MAX_DRAFTS {
                break;
            }
            let Some(stored) = drafts::read(&entry) else {
                continue;
            };
            let key = pending_key(&stored_key, stored.pending.as_ref());
            if self.drafts.contains_key(&key) {
                continue;
            }
            let bytes = drafts::entry_bytes(&key, &entry);
            if bytes > drafts::MAX_DRAFT_BYTES || total + bytes > drafts::MAX_DRAFTS_TOTAL_BYTES {
                continue;
            }
            total += bytes;
            count += 1;
            let attachments = stored
                .attachments
                .iter()
                .map(|attachment| Attachment {
                    id: self.next_attachment_id(),
                    mime_type: attachment.mime_type.clone(),
                    size: attachment.size,
                    reference: Some(attachment.reference.clone()),
                })
                .collect();
            if stored.images > 0 {
                self.draft_notices
                    .insert(key.clone(), DraftNotice::ImagesLost);
            }
            if let Some(folder) = stored.ends_in {
                self.compose.ending.insert(key.clone(), folder);
            }
            if let Some(mut pending) = stored.pending {
                pending.restored = true;
                self.compose.attempts.insert(key.clone(), pending);
            }
            self.drafts.insert(
                key,
                Draft {
                    text: stored.text,
                    mentioned: stored.mentioned,
                    files: stored.files,
                    attachments,
                },
            );
        }
    }

    /// What a restart brings back: a message on its way counts as a draft until delivered.
    fn stored_draft(&self, key: &str) -> Option<Value> {
        let typed = self.drafts.get(key);
        let sent = self
            .outgoing
            .get(key)
            .filter(|sent| sent.stage != Stage::Delivered);
        let attempt = self.compose.attempts.get(key);
        let stored = match (sent, typed) {
            (None, _) => drafts::store(typed, attempt),
            (Some(sent), Some(typed)) => {
                drafts::store(Some(&drafts::join(&sent.draft, typed)), None)
            }
            (Some(sent), None) => drafts::store(Some(&sent.draft), attempt),
        };
        let mut stored = stored?;
        stored.ends_in = self.ending_folder(key);
        serde_json::to_value(stored).ok()
    }

    /// The folder of a thread its agent cannot reopen, which is gone once Verre closes.
    fn ending_folder(&self, key: &str) -> Option<String> {
        let Some(thread) = self.threads.get(key) else {
            return self.compose.ending.get(key).cloned();
        };
        let resumes = thread.resumable
            && self
                .agents
                .iter()
                .find(|agent| agent.id == thread.agent_id)
                .is_none_or(|agent| agent.capabilities.resume);
        (!resumes).then(|| thread.cwd.clone().unwrap_or_default())
    }

    /// Moves drafts whose thread ended with the last run to a new thread in the same folder.
    pub(super) fn rescue_ended_drafts(&mut self) {
        for (key, folder) in std::mem::take(&mut self.compose.ending) {
            if !self.drafts.contains_key(&key) || self.threads.contains_key(&key) {
                continue;
            }
            let params = json!({ "threadId": key, "before": 1, "limit": 1 });
            self.call::<Value>("threads.items", params, move |store, result| {
                let gone = result.is_err_and(|error| {
                    error.is(ErrorCode::NotFound) || error.is(ErrorCode::NotResumable)
                });
                if !gone {
                    return;
                }
                let Some(draft) = store.drafts.remove(&key) else {
                    return;
                };
                let target = new_draft_key(Some(folder.as_str()).filter(|f| !f.is_empty()));
                let draft = match store.drafts.get(&target) {
                    Some(typed) => drafts::join(&draft, typed),
                    None => draft,
                };
                store.drafts.insert(target.clone(), draft);
                store.persist_drafts(&target, None, &[key]);
                store.touch();
            });
        }
    }

    fn persist_drafts(&mut self, key: &str, moved_from: Option<&str>, removed: &[String]) {
        let mut recovery = self.host_recovery();
        let mut merged: Vec<(String, Value)> = recovery
            .drafts
            .into_iter()
            .filter(|(key, _)| !removed.iter().any(|gone| gone == key))
            .filter_map(|(key, entry)| {
                let read = drafts::read(&entry)?;
                Some((key, serde_json::to_value(read).ok()?))
            })
            .collect();
        let draft = self.stored_draft(key);
        if let Some(from) = moved_from {
            let same = merged.iter().any(|(existing, entry)| {
                existing == from
                    && entry.get("text") == draft.as_ref().and_then(|draft| draft.get("text"))
            });
            if same {
                merged.retain(|(existing, _)| existing != from);
            }
        }
        merged.retain(|(existing, _)| existing != key);
        if let Some(draft) = &draft {
            merged.push((key.to_owned(), draft.clone()));
        }
        let kept = drafts::keep_recent(merged);
        let fits = draft.is_none() || kept.contains_key(key);
        recovery.drafts = kept;
        self.set_host_recovery(recovery);
        self.kept_draft_notice(key, fits);
        let immediate = draft.is_none() || self.compose.attempts.contains_key(key);
        self.write_recovery(immediate);
    }

    pub(super) fn persist_removed(&mut self, first: &str, removed: &[String]) {
        let removed: Vec<String> = removed.to_vec();
        self.persist_drafts(first, None, &removed);
    }

    /// Warns when the draft being typed will not survive a restart.
    fn kept_draft_notice(&mut self, key: &str, kept: bool) {
        if self.stored_draft(key).is_none() {
            self.set_draft_notice(key, None);
        } else if !kept {
            self.set_draft_notice(key, Some(DraftNotice::NotKept));
        } else if self.draft_notices.get(key) == Some(&DraftNotice::NotKept) {
            self.set_draft_notice(key, None);
        }
    }

    fn set_draft_notice(&mut self, key: &str, notice: Option<DraftNotice>) {
        match notice {
            Some(notice) => {
                self.draft_notices.insert(key.to_owned(), notice);
            }
            None => {
                self.draft_notices.remove(key);
            }
        }
    }

    pub fn dismiss_draft_notice(&mut self, key: &str) {
        self.set_draft_notice(key, None);
        self.touch();
    }

    pub fn dismiss_unconfirmed_draft(&mut self, key: &str) {
        self.unconfirmed_drafts.remove(key);
        self.touch();
    }

    /// "Resend anyway": the next send gets a new id.
    pub fn confirm_verbatim_resend(&mut self, key: &str) {
        self.compose.attempts.remove(key);
        self.persist_drafts(key, None, &[]);
        self.unconfirmed_drafts.remove(key);
        self.touch();
    }

    // --- drafts ---------------------------------------------------------------------------------

    pub fn draft(&self, key: &str) -> Option<&Draft> {
        self.drafts.get(key)
    }

    pub fn is_sending(&self, key: &str) -> bool {
        self.outgoing
            .get(key)
            .is_some_and(|outgoing| outgoing.stage != Stage::Delivered)
    }

    /// The message to show at the end of a thread until the thread itself has it.
    pub fn shown_outgoing(&self, key: &str) -> Option<&Outgoing> {
        let outgoing = self.outgoing.get(key)?;
        let after = outgoing.after?;
        let last = self
            .open
            .get(key)
            .and_then(super::OpenThread::last_user_ordinal)
            .map_or(-1, |ordinal| ordinal as i64);
        (last <= after).then_some(outgoing)
    }

    pub fn update_draft(&mut self, key: &str, update: impl FnOnce(&mut Draft)) {
        let previous = self.drafts.get(key).cloned().unwrap_or_default();
        let mut draft = previous.clone();
        update(&mut draft);
        let changed = draft != previous;
        if changed && !self.is_sending(key) {
            self.compose.attempts.remove(key);
        }
        if draft.is_empty() {
            self.drafts.remove(key);
        } else {
            self.drafts.insert(key.to_owned(), draft.clone());
        }
        if !draft.attachments.is_empty()
            && self.draft_notices.get(key) == Some(&DraftNotice::ImagesLost)
        {
            self.set_draft_notice(key, None);
        }
        if changed {
            self.unconfirmed_drafts.remove(key);
        }
        self.persist_drafts(key, None, &[]);
        self.touch();
    }

    /// Moves a new-thread draft to the folder now chosen, unless that would lose something.
    pub fn retarget_new_draft(&mut self, from: Option<&str>, to: Option<&str>) {
        let source = new_draft_key(from);
        let destination = new_draft_key(to);
        if source == destination
            || self.compose.attempts.contains_key(&source)
            || self.outgoing.contains_key(&source)
            || self.drafts.contains_key(&destination)
        {
            return;
        }
        let Some(draft) = self.drafts.get(&source).cloned() else {
            return;
        };
        if let Some(saved) = self
            .host_recovery()
            .drafts
            .get(&destination)
            .and_then(drafts::read)
        {
            let attachments = saved
                .attachments
                .iter()
                .map(|attachment| Attachment {
                    id: self.next_attachment_id(),
                    mime_type: attachment.mime_type.clone(),
                    size: attachment.size,
                    reference: Some(attachment.reference.clone()),
                })
                .collect();
            self.drafts.insert(
                destination,
                Draft {
                    text: saved.text,
                    mentioned: saved.mentioned,
                    files: saved.files,
                    attachments,
                },
            );
            return;
        }
        self.drafts.remove(&source);
        self.drafts.insert(destination.clone(), draft);
        self.persist_drafts(&destination, Some(&source), &[]);
        self.touch();
    }

    /// Puts a sent message back in the composer, above what is already there. Returns false when
    /// part of it has no data left to restore.
    pub fn restore_draft(&mut self, key: &str, content: &[ContentBlock]) -> bool {
        use base64::Engine as _;
        let mut text = Vec::new();
        let mut mentioned = Vec::new();
        let mut attachments = Vec::new();
        let mut images = 0;
        for block in content {
            match block {
                ContentBlock::Text { text: part } => text.push(part.clone()),
                ContentBlock::File { path, .. } => mentioned.push(path.clone()),
                ContentBlock::Image {
                    mime_type, data, ..
                } => {
                    images += 1;
                    let Some(bytes) =
                        data.as_deref()
                            .filter(|data| !data.is_empty())
                            .and_then(|data| {
                                base64::engine::general_purpose::STANDARD.decode(data).ok()
                            })
                    else {
                        continue;
                    };
                    let id = self.next_attachment_id();
                    attachments.push(Attachment {
                        id,
                        mime_type: mime_type.clone(),
                        size: bytes.len() as u64,
                        reference: None,
                    });
                    self.compose
                        .sources
                        .insert(id, AttachmentSource::Bytes(bytes.into()));
                }
            }
        }
        let complete = attachments.len() == images;
        let text = text.join("\n");
        let (mentioned, files): (Vec<_>, Vec<_>) = mentioned
            .into_iter()
            .partition(|path| drafts::mentions_path(&text, path));
        let restored = Draft {
            text,
            attachments: attachments.clone(),
            mentioned,
            files,
        };
        self.update_draft(key, |current| *current = drafts::join(&restored, current));
        for attachment in attachments {
            self.upload(attachment.id);
        }
        complete
    }

    // --- attachments ----------------------------------------------------------------------------

    /// Adds images to a draft; they upload right away.
    pub fn attach_images(
        &mut self,
        key: &str,
        images: Vec<(String, u64, AttachmentSource)>,
    ) -> Vec<u64> {
        let mut added = Vec::new();
        for (mime_type, size, source) in images {
            let id = self.next_attachment_id();
            self.compose.sources.insert(id, source);
            added.push(Attachment {
                id,
                mime_type,
                size,
                reference: None,
            });
        }
        let ids: Vec<u64> = added.iter().map(|attachment| attachment.id).collect();
        self.update_draft(key, |draft| draft.attachments.extend(added));
        for id in &ids {
            self.upload(*id);
        }
        ids
    }

    pub fn attachment_source(&self, id: u64) -> Option<&AttachmentSource> {
        self.compose.sources.get(&id)
    }

    pub fn remove_attachment(&mut self, key: &str, id: u64) {
        self.update_draft(key, |draft| {
            draft.attachments.retain(|attachment| attachment.id != id)
        });
    }

    fn upload(&mut self, id: u64) {
        if let Some(source) = self.compose.sources.get(&id).cloned() {
            if self.compose.uploading.insert(id) {
                self.effects.push(Effect::Upload {
                    attachment: id,
                    source,
                });
            }
        }
    }

    fn attachment_owner(&self, id: u64) -> Option<(String, bool)> {
        let holds = |draft: &Draft| draft.attachments.iter().any(|a| a.id == id);
        if let Some((key, _)) = self.drafts.iter().find(|(_, draft)| holds(draft)) {
            return Some((key.clone(), false));
        }
        self.outgoing
            .iter()
            .find(|(_, outgoing)| holds(&outgoing.draft))
            .map(|(key, _)| (key.clone(), true))
    }

    fn edit_attachment(
        &mut self,
        id: u64,
        edit: impl FnOnce(&mut Vec<Attachment>),
    ) -> Option<String> {
        let (key, sending) = self.attachment_owner(id)?;
        if sending {
            if let Some(outgoing) = self.outgoing.get_mut(&key) {
                edit(&mut outgoing.draft.attachments);
            }
        } else if let Some(draft) = self.drafts.get_mut(&key) {
            edit(&mut draft.attachments);
            if draft.is_empty() {
                self.drafts.remove(&key);
            }
        }
        self.persist_drafts(&key, None, &[]);
        Some(key)
    }

    pub fn attachment_error_text(&self, error: &UploadError) -> String {
        match error {
            UploadError::TooLarge => self.tr("composer.imageTooLarge").into(),
            UploadError::NotImage => self.tr("composer.imageType").into(),
            UploadError::Gone => self.tr("composer.imageUpload").into(),
            UploadError::Failed(message) => message.clone(),
        }
    }

    pub fn uploaded(&mut self, id: u64, result: Result<Uploaded, UploadError>) {
        self.compose.uploading.remove(&id);
        match result {
            Ok(uploaded) => {
                let reference = uploaded.reference.clone();
                let patched = self.edit_attachment(id, |attachments| {
                    if let Some(attachment) = attachments.iter_mut().find(|a| a.id == id) {
                        attachment.reference = Some(uploaded.reference);
                        attachment.mime_type = uploaded.mime_type;
                        attachment.size = uploaded.size;
                    }
                });
                if patched.is_none() {
                    self.effects.push(Effect::RemoveAttachment(reference));
                }
                let mut ready = Vec::new();
                for (at, waiting) in self.compose.waiting.iter_mut().enumerate() {
                    waiting.uploads.remove(&id);
                    if waiting.uploads.is_empty() {
                        ready.push(at);
                    }
                }
                for at in ready.into_iter().rev() {
                    let waiting = self.compose.waiting.remove(at);
                    self.deliver(waiting.key, waiting.id, waiting.kind, waiting.running);
                }
            }
            Err(error) => {
                let failed: Vec<usize> = self
                    .compose
                    .waiting
                    .iter()
                    .enumerate()
                    .filter(|(_, waiting)| waiting.uploads.contains(&id))
                    .map(|(at, _)| at)
                    .collect();
                let sending = !failed.is_empty();
                for at in failed.into_iter().rev() {
                    let waiting = self.compose.waiting.remove(at);
                    self.return_outgoing(&waiting.key, &waiting.id);
                }
                let fin = matches!(error, UploadError::TooLarge | UploadError::NotImage);
                if fin {
                    self.edit_attachment(id, |attachments| attachments.retain(|a| a.id != id));
                }
                if fin || sending {
                    let text = self.attachment_error_text(&error);
                    self.toast_error(text);
                }
            }
        }
        self.touch();
    }

    /// Asks for a restored image's bytes to preview it.
    pub fn load_attachment(&mut self, id: u64) {
        if self.compose.sources.contains_key(&id) || self.compose.previews.contains(&id) {
            return;
        }
        let Some((key, sending)) = self.attachment_owner(id) else {
            return;
        };
        let draft = if sending {
            self.outgoing.get(&key).map(|outgoing| &outgoing.draft)
        } else {
            self.drafts.get(&key)
        };
        let reference = draft
            .and_then(|draft| draft.attachments.iter().find(|a| a.id == id))
            .and_then(|a| a.reference.clone());
        if let Some(reference) = reference {
            self.compose.previews.insert(id);
            self.effects.push(Effect::ReadAttachment {
                attachment: id,
                reference,
            });
        }
    }

    pub fn attachment_loaded(&mut self, id: u64, result: Result<Bytes, UploadError>) {
        self.compose.previews.remove(&id);
        match result {
            Ok(bytes) => {
                self.compose
                    .sources
                    .insert(id, AttachmentSource::Bytes(bytes));
            }
            Err(UploadError::Gone) => {
                if let Some(key) =
                    self.edit_attachment(id, |attachments| attachments.retain(|a| a.id != id))
                {
                    self.set_draft_notice(&key, Some(DraftNotice::ImagesLost));
                }
            }
            Err(_) => {}
        }
        self.touch();
    }

    /// Images no draft or outgoing message holds are deleted on the core.
    pub(super) fn release_attachments(&mut self) {
        let held: HashMap<u64, Option<String>> = self
            .drafts
            .values()
            .chain(self.outgoing.values().map(|outgoing| &outgoing.draft))
            .flat_map(|draft| &draft.attachments)
            .map(|attachment| (attachment.id, attachment.reference.clone()))
            .collect();
        let references: HashSet<&String> = held.values().flatten().collect();
        let dropped: Vec<(u64, Option<String>)> = self
            .compose
            .held
            .iter()
            .filter(|(id, _)| !held.contains_key(id))
            .map(|(id, reference)| (*id, reference.clone()))
            .collect();
        for (id, reference) in dropped {
            self.compose.sources.remove(&id);
            if let Some(reference) = reference.filter(|r| !references.contains(r)) {
                self.effects.push(Effect::RemoveAttachment(reference));
            }
        }
        self.compose.held = held;
    }

    // --- sending --------------------------------------------------------------------------------

    fn patch_outgoing(&mut self, key: &str, id: &str, patch: impl FnOnce(&mut Outgoing)) {
        if let Some(outgoing) = self.outgoing.get_mut(key).filter(|o| o.id == id) {
            patch(outgoing);
        }
    }

    pub(super) fn drop_outgoing(&mut self, key: &str, id: &str) {
        if self.outgoing.get(key).is_some_and(|o| o.id == id) {
            self.outgoing.remove(key);
        }
    }

    /// Puts a message that did not go out back into the composer, above what was typed since.
    fn return_outgoing(&mut self, key: &str, id: &str) {
        if self.outgoing.get(key).is_none_or(|o| o.id != id) {
            return;
        }
        let Some(current) = self.outgoing.remove(key) else {
            return;
        };
        let typed = self.drafts.get(key).cloned();
        let draft = match &typed {
            Some(typed) => drafts::join(&current.draft, typed),
            None => current.draft,
        };
        if !draft.text.is_empty() || !draft.attachments.is_empty() {
            self.drafts.insert(key.to_owned(), draft);
        }
        if typed.is_some() {
            self.compose.attempts.remove(key);
        }
        self.persist_drafts(key, None, &[]);
    }

    /// Takes the draft out of the composer at once and sends it. It comes back when it could not
    /// be sent or the user takes it back.
    pub fn send_draft(&mut self, key: &str, kind: SendKind) {
        if self.is_sending(key) {
            return;
        }
        let Some(draft) = self.drafts.remove(key) else {
            return;
        };
        let summary = self
            .threads
            .get(key)
            .or_else(|| self.open.get(key).map(|open| &open.summary));
        let running = summary.is_some_and(|s| {
            matches!(
                s.status,
                ThreadStatus::Running | ThreadStatus::AwaitingInput
            )
        });
        let starting = !summary.is_some_and(|s| s.live);
        let id = random_id();
        let after = (!running).then(|| {
            self.open
                .get(key)
                .and_then(super::OpenThread::last_user_ordinal)
                .map_or(-1, |ordinal| ordinal as i64)
        });
        let pending: HashSet<u64> = draft
            .attachments
            .iter()
            .filter(|attachment| attachment.reference.is_none())
            .map(|attachment| attachment.id)
            .collect();
        self.outgoing.insert(
            key.to_owned(),
            Outgoing {
                id: id.clone(),
                draft,
                since: self.now,
                stage: Stage::Uploading,
                starting,
                after,
            },
        );
        if starting {
            self.schedule(SLOW_START_MS + 100, Timer::SlowStart);
        }
        if let Some(thread) = self.open.get_mut(key) {
            thread.history = None;
            thread.loading_newer = false;
            thread.scroll_signal += 1;
            thread.revision += 1;
        }
        self.touch();
        if pending.is_empty() {
            self.deliver(key.to_owned(), id, kind, running);
            return;
        }
        for attachment in &pending {
            self.upload(*attachment);
        }
        self.compose.waiting.push(Waiting {
            key: key.to_owned(),
            id,
            kind,
            running,
            uploads: pending,
        });
    }

    fn content(draft: &Draft) -> Vec<ContentBlock> {
        let mut content = Vec::new();
        let extra_mentions: Vec<String> = draft
            .files
            .iter()
            .filter(|path| !drafts::mentions_path(&draft.text, path))
            .map(|path| format!("@{path}"))
            .collect();
        let mut text = draft.text.trim().to_owned();
        if !extra_mentions.is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&extra_mentions.join(" "));
        }
        if !text.is_empty() {
            content.push(ContentBlock::Text { text });
        }
        content.extend(draft.attachments.iter().filter_map(|attachment| {
            Some(ContentBlock::Image {
                mime_type: attachment.mime_type.clone(),
                data: None,
                uri: Some(format!(
                    "{ATTEMPT_PREFIX}{}",
                    attachment.reference.as_ref()?
                )),
            })
        }));
        let mut seen = HashSet::new();
        for path in draft
            .mentioned
            .iter()
            .filter(|path| drafts::mentions_path(&draft.text, path))
            .chain(draft.files.iter())
        {
            if seen.insert(path.as_str()) {
                content.push(ContentBlock::File {
                    path: path.clone(),
                    name: Some(basename(path).to_owned()),
                });
            }
        }
        content
    }

    fn deliver(&mut self, key: String, id: String, kind: SendKind, running: bool) {
        let Some(outgoing) = self.outgoing.get_mut(&key).filter(|o| o.id == id) else {
            return;
        };
        outgoing.stage = Stage::Requested;
        let content = Self::content(&outgoing.draft);
        let target = match &kind {
            SendKind::Thread => key.clone(),
            SendKind::Start {
                agent_id,
                cwd,
                options,
            } => json!([agent_id, cwd, options.iter().collect::<Vec<_>>()]).to_string(),
        };
        let previous = self
            .compose
            .attempts
            .get(&key)
            .filter(|previous| previous.restored || previous.target == target)
            .cloned();
        let recovering = previous.is_some();
        let attempt = previous.unwrap_or_else(|| SendAttempt {
            id: random_id(),
            target,
            restored: false,
        });
        self.compose.attempts.insert(key.clone(), attempt.clone());
        self.persist_drafts(&key, None, &[]);
        let send = Delivery {
            key,
            id,
            attempt,
            content,
            kind,
            running,
        };
        // As the web does on submit: the next new thread starts from this agent and project.
        if !recovering && matches!(send.kind, SendKind::Start { .. }) {
            self.remember_start();
        }
        self.request_delivery(send, recovering);
    }

    /// A lost connection leaves open whether the message arrived. Asking for its receipt waits in
    /// the transport until the connection is back.
    fn request_delivery(&mut self, send: Delivery, recovering: bool) {
        let (method, mut params) = match &send.kind {
            SendKind::Thread => (
                "threads.send",
                json!({"threadId": send.key, "content": send.content}),
            ),
            SendKind::Start {
                agent_id,
                cwd,
                options,
            } => (
                "threads.start",
                json!({"agentId": agent_id, "cwd": cwd, "content": send.content, "options": options}),
            ),
        };
        params["clientMessageId"] = send.attempt.id.as_str().into();
        if recovering {
            params["recoverOnly"] = true.into();
        }
        self.call::<Value>(method, params, move |store, result| match result {
            Err(error) if store.compose.taken_back.contains(&send.attempt.id) => {
                let error = RequestError::new(ErrorCode::Cancelled, error.message);
                store.delivered(send, Err(error));
            }
            Err(error) if error.is_disconnected() => store.request_delivery(send, true),
            result => store.delivered(send, result),
        });
    }
    fn delivered(&mut self, send: Delivery, result: Result<Value, RequestError>) {
        let Delivery {
            key,
            id,
            attempt,
            kind,
            running,
            ..
        } = send;
        let unknown = matches!(&result, Err(error) if error.is(ErrorCode::DeliveryUnknown));
        if unknown {
            self.unconfirmed_drafts.insert(key.clone());
        } else {
            self.unconfirmed_drafts.remove(&key);
        }
        self.compose.taken_back.remove(&attempt.id);
        if !unknown && self.compose.attempts.get(&key) == Some(&attempt) {
            self.compose.attempts.remove(&key);
            self.persist_drafts(&key, None, &[]);
        }
        let result = result.and_then(|value| match kind {
            SendKind::Thread => Ok(()),
            SendKind::Start { .. } => {
                let result: ThreadResult = serde_json::from_value(value)
                    .map_err(|error| RequestError::new(ErrorCode::Internal, error.to_string()))?;
                self.started(&key, result);
                Ok(())
            }
        });
        if self.outgoing.get(&key).is_none_or(|o| o.id != id) {
            return;
        }
        match result {
            Ok(()) => {
                if running {
                    self.outgoing.remove(&key);
                } else {
                    self.patch_outgoing(&key, &id, |o| o.stage = Stage::Delivered);
                    self.schedule(
                        DELIVERED_MS,
                        Timer::Delivered {
                            key: key.clone(),
                            id,
                        },
                    );
                }
                self.persist_drafts(&key, None, &[]);
            }
            Err(error) => {
                self.return_outgoing(&key, &id);
                if error.needs_sign_in() && self.open.contains_key(&key) {
                    self.sign_in_required.insert(key.clone());
                }
                if unknown {
                    let text = self.tr("composer.deliveryUnknown");
                    self.toast_error(text);
                } else if !error.is(ErrorCode::Cancelled) {
                    self.toast_error(error.message);
                }
            }
        }
    }

    fn started(&mut self, key: &str, result: ThreadResult) {
        let thread = result.thread;
        self.merge_summaries(vec![thread.clone()]);
        if let Some(cwd) = thread.cwd.as_deref() {
            self.show_project_of(cwd);
        }
        // The new-thread page is empty again: the thread takes over the message on its way and
        // anything typed while the agent was starting.
        let typed = self.drafts.remove(key);
        if let Some(mut sent) = self.outgoing.remove(key) {
            sent.stage = Stage::Delivered;
            sent.after = Some(-1);
            let id = sent.id.clone();
            self.outgoing.insert(thread.id.clone(), sent);
            self.schedule(
                DELIVERED_MS,
                Timer::Delivered {
                    key: thread.id.clone(),
                    id,
                },
            );
        }
        self.persist_drafts(key, None, &[]);
        if let Some(typed) = typed {
            self.drafts.insert(thread.id.clone(), typed);
            self.persist_drafts(&thread.id, None, &[]);
        }
        let wrote = |route: &Route| {
            matches!(route, Route::New { project, .. }
                if new_draft_key(project.as_deref()) == key)
        };
        if wrote(&self.route) {
            self.navigate(Route::Thread(thread.id), false);
        } else if self.started_beside(&thread.id, wrote) {
            self.touch_lists();
        } else if !self.viewed(&thread.id)
            && !self.is_opening(&thread.id)
            && !self.open.contains_key(&thread.id)
        {
            self.send_quietly("threads.close", json!({ "threadId": thread.id }));
        }
    }

    /// Takes a message back while its agent is still starting. Too late once the agent has it.
    pub fn cancel_send(&mut self, key: &str) {
        let Some(outgoing) = self.outgoing.get(key) else {
            return;
        };
        let id = outgoing.id.clone();
        if outgoing.stage == Stage::Uploading {
            self.compose.waiting.retain(|waiting| waiting.id != id);
            self.return_outgoing(key, &id);
            self.touch();
            return;
        }
        if outgoing.stage != Stage::Requested {
            return;
        }
        let Some(attempt) = self.compose.attempts.get(key).map(|a| a.id.clone()) else {
            return;
        };
        self.compose.taken_back.insert(attempt.clone());
        let params = json!({ "clientMessageId": attempt });
        self.call::<ThreadCancelSendResult>("threads.cancelSend", params, move |store, result| {
            match result {
                Ok(result) if result.cancelled => {}
                Ok(_) => {
                    store.compose.taken_back.remove(&attempt);
                }
                Err(error) => {
                    store.compose.taken_back.remove(&attempt);
                    store.toast_error(error.message);
                }
            }
        });
    }

    // --- queue ----------------------------------------------------------------------------------

    /// Removes a queued message from the core and hands over its content, or nothing once the
    /// agent has it. A second caller waits for the first and gets nothing.
    fn take_queued(
        &mut self,
        thread_id: &str,
        queue_id: &str,
        then: impl FnOnce(&mut Store, Result<Vec<ContentBlock>, RequestError>) + 'static,
    ) {
        let key = (thread_id.to_owned(), queue_id.to_owned());
        if let Some(waiters) = self.compose.taking_back.get_mut(&key) {
            waiters.push(Box::new(move |store| then(store, Ok(Vec::new()))));
            return;
        }
        self.compose.taking_back.insert(key.clone(), Vec::new());
        let params = json!({"threadId": thread_id, "queueId": queue_id});
        self.call::<ThreadQueueCancelResult>(
            "threads.cancelQueued",
            params,
            move |store, result| {
                let waiters = store.compose.taking_back.remove(&key).unwrap_or_default();
                then(
                    store,
                    result.map(|result| result.cancelled.map(|m| m.content).unwrap_or_default()),
                );
                for waiter in waiters {
                    waiter(store);
                }
            },
        );
    }

    /// Sends the messages a restart or an ended session left waiting.
    pub fn send_queued(&mut self, thread_id: &str) {
        let params = json!({ "threadId": thread_id });
        self.call::<Value>("threads.sendQueued", params, |store, result| {
            if let Err(error) = result {
                store.toast_error(error.message);
            }
        });
    }

    pub fn cancel_queued(&mut self, thread_id: &str, queue_id: &str) {
        let id = thread_id.to_owned();
        self.take_queued(thread_id, queue_id, move |store, result| match result {
            Ok(content) if !content.is_empty() => {
                store.restore_draft(&id, &content);
                store.effects.push(Effect::FocusComposer(id));
            }
            Ok(_) => {}
            Err(error) => store.toast_error(error.message),
        });
    }

    /// Answers a request. The answer holds while the connection is down and goes out again once
    /// it is back.
    pub fn respond(&mut self, thread_id: &str, request_id: &str, resolution: RequestResolution) {
        if self.answering.contains_key(request_id) {
            return;
        }
        self.answering
            .insert(request_id.to_owned(), resolution.clone());
        self.deliver_answer(
            thread_id.to_owned(),
            request_id.to_owned(),
            resolution,
            false,
        );
    }

    fn deliver_answer(
        &mut self,
        thread_id: String,
        request_id: String,
        resolution: RequestResolution,
        resent: bool,
    ) {
        let params = json!({
            "threadId": thread_id, "requestId": request_id, "resolution": resolution,
        });
        self.call::<Value>("threads.respond", params, move |store, result| {
            match result {
                Err(error) if error.is_disconnected() => {
                    store.deliver_answer(thread_id, request_id, resolution, true);
                    return;
                }
                // The first copy may have arrived before the connection went.
                Err(error) if error.is(ErrorCode::NotFound) => {
                    if !resent {
                        store.toast_error(store.tr("request.noLongerPending").to_owned());
                    }
                }
                Err(error) => store.toast_error(error.message),
                Ok(_) => {}
            }
            store.answering.remove(&request_id);
        });
    }

    pub(super) fn stop_ignored(&mut self, thread_id: &str) {
        let Some(stop) = self.stopping.get_mut(thread_id) else {
            return;
        };
        *stop = Stop::Stuck;
        let summary = self.threads.get(thread_id);
        let agent_id = summary.map(|summary| summary.agent_id.as_str());
        let agent = self
            .agents
            .iter()
            .find(|agent| Some(agent.id.as_str()) == agent_id)
            .map(|agent| agent.name.as_str())
            .or(agent_id)
            .unwrap_or_default();
        self.toast_info(self.trv("thread.stuck", &[("agent", agent)]));
        self.touch();
    }

    /// Stopping drops the queue, so its messages go back to the composer first.
    pub fn interrupt(&mut self, thread_id: &str) {
        match self.stopping.get(thread_id) {
            Some(Stop::Asked) => return,
            Some(Stop::Stuck) => {
                self.detach_prompt = Some(DetachPrompt {
                    thread_id: thread_id.to_owned(),
                    reason: DetachReason::Stuck,
                });
                return self.touch();
            }
            None => self.stopping.insert(thread_id.to_owned(), Stop::Asked),
        };
        let queue: Vec<String> = self
            .open
            .get(thread_id)
            .map(|thread| thread.queue.iter().map(|m| m.id.clone()).collect())
            .unwrap_or_default();
        let thread = thread_id.to_owned();
        let thread_id = thread_id.to_owned();
        let finish = move |store: &mut Store, taken: Vec<Vec<ContentBlock>>| {
            for content in taken.iter().rev().filter(|content| !content.is_empty()) {
                store.restore_draft(&thread_id, content);
            }
            let params = json!({ "threadId": thread_id });
            store.call::<Value>("threads.interrupt", params, move |store, result| {
                if let Err(error) = result {
                    store.stopping.remove(&thread_id);
                    store.toast_error(error.message);
                } else if store.stopping.contains_key(&thread_id) {
                    store.schedule(STOP_PATIENCE, Timer::Stuck(thread_id));
                }
            });
        };
        if queue.is_empty() {
            finish(self, Vec::new());
            return;
        }
        type Taken = Rc<RefCell<(Vec<Vec<ContentBlock>>, usize)>>;
        let taken: Taken = Rc::new(RefCell::new((vec![Vec::new(); queue.len()], queue.len())));
        let finish = Rc::new(RefCell::new(Some(finish)));
        for (at, queue_id) in queue.iter().enumerate() {
            let taken = taken.clone();
            let finish = finish.clone();
            self.take_queued(&thread, queue_id, move |store, result| {
                let done = {
                    let mut state = taken.borrow_mut();
                    state.0[at] = result.unwrap_or_default();
                    state.1 -= 1;
                    (state.1 == 0).then(|| std::mem::take(&mut state.0))
                };
                let finish = finish.borrow_mut().take_if(|_| done.is_some());
                if let (Some(done), Some(finish)) = (done, finish) {
                    finish(store, done);
                }
            });
        }
    }
}
struct Delivery {
    key: String,
    id: String,
    attempt: SendAttempt,
    content: Vec<ContentBlock>,
    kind: SendKind,
    running: bool,
}

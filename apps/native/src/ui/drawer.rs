//! The right drawer: changes, linked sessions, side questions, raw log and file preview.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};

use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Editor, EditorState, InputEvent, Textarea, TextareaState},
    spinner::Spinner,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    format::{basename, bytes, relative_to_cwd},
    markdown::Files,
    store::{RightDrawer, Route},
    thread_state,
    timeline::diff_stats,
};
use verre_proto::{
    Item, ItemKind, RawDirection, RawEntry, ThreadStatus, ToolContent, ToolKind, ToolStatus,
    rpc::{FilePreviewContent, GitDiffResult, OpenTarget, ThreadRawResult, WorkspaceFileResult},
};

use super::widgets::dp;
use super::{
    actions as app_actions, chrome, code, lightbox,
    markdown::{Links, MarkdownCache, Source},
    requests::RequestDock,
    rows,
    timeline::TimelineView,
    widgets,
};
use crate::{
    model::{Model, ModelEvent},
    theme,
};

pub struct EditedFile {
    pub path: String,
    pub added: u64,
    pub removed: u64,
}

/// Files this thread's own edit calls changed, aggregated by path.
/// How the last call that started a linked session ended, with its exit code.
fn launch_of(items: &[Item], child: &str) -> Option<(ToolStatus, Option<i32>)> {
    items.iter().rev().find_map(|item| match &item.kind {
        ItemKind::ToolCall(call) if call.child_thread_ids.iter().any(|id| id == child) => {
            let code = call.content.iter().find_map(|block| match block {
                ToolContent::Terminal { exit_code, .. }
                | ToolContent::Omitted { exit_code, .. } => *exit_code,
                _ => None,
            });
            Some((call.status, code))
        }
        _ => None,
    })
}

pub fn edited_files(items: &[Item]) -> Vec<EditedFile> {
    let mut files: Vec<EditedFile> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for item in items {
        let ItemKind::ToolCall(call) = &item.kind else {
            continue;
        };
        if !matches!(
            call.kind,
            ToolKind::Edit | ToolKind::Delete | ToolKind::Move
        ) || call.status == ToolStatus::Failed
        {
            continue;
        }
        let mut changes: Vec<(String, u64, u64)> = Vec::new();
        for content in &call.content {
            match content {
                ToolContent::Diff { path, .. } => {
                    let (added, removed) = diff_stats(std::slice::from_ref(content));
                    changes.push((path.clone(), added, removed));
                }
                ToolContent::Omitted { files, .. } => {
                    for file in files {
                        changes.push((
                            file.path.clone(),
                            u64::from(file.additions),
                            u64::from(file.deletions),
                        ));
                    }
                }
                _ => {}
            }
        }
        for (path, added, removed) in changes {
            let at = *index.entry(path.clone()).or_insert_with(|| {
                files.push(EditedFile {
                    path,
                    added: 0,
                    removed: 0,
                });
                files.len() - 1
            });
            files[at].added += added;
            files[at].removed += removed;
        }
    }
    files
}

enum Loaded<T> {
    Loading,
    Ready(T),
    Failed(String),
}

#[derive(Default)]
struct Changes {
    cwd: String,
    expanded: HashSet<String>,
    diffs: HashMap<String, Loaded<GitDiffResult>>,
}

struct Raw {
    thread: String,
    stamp: usize,
    entries: Loaded<Vec<RawEntry>>,
    filter: Option<RawDirection>,
}

struct Preview {
    cwd: String,
    path: String,
    result: Loaded<WorkspaceFileResult>,
    source: bool,
    /// The file as a picture, decoded once: an image, or an SVG's rendered view.
    picture: Option<Arc<Image>>,
    /// The read-only source view, with the wrap setting it was given.
    editor: Option<(Entity<EditorState>, bool)>,
}

impl Preview {
    /// The text and language of the source view, unless a rendered view shows instead. A line
    /// to point at always shows the source.
    fn source_text(&self, line: Option<u32>) -> Option<(&str, &str)> {
        let Loaded::Ready(result) = &self.result else {
            return None;
        };
        let FilePreviewContent::Text { text, language, .. } = &result.content else {
            return None;
        };
        let markdown = language.as_deref() == Some("markdown") || self.path.ends_with(".md");
        let rendered = !self.source && line.is_none() && (markdown || self.picture.is_some());
        (!rendered).then(|| (text.as_str(), language.as_deref().unwrap_or("plaintext")))
    }

    /// Builds the source view once it shows, and keeps its wrapping up to date.
    fn sync_editor(
        &mut self,
        line: Option<u32>,
        wrap: bool,
        window: &mut Window,
        cx: &mut Context<Drawer>,
    ) {
        if let Some((editor, wrapped)) = &mut self.editor {
            if *wrapped != wrap {
                *wrapped = wrap;
                editor.update(cx, |state, cx| state.set_soft_wrap(wrap, window, cx));
            }
            return;
        }
        let Some((text, language)) = self.source_text(line) else {
            return;
        };
        let (text, language) = (text.to_owned(), language.to_owned());
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .line_number(true)
                .folding(false)
                .soft_wrap(wrap)
                .default_value(text)
        });
        if let Some(line) = line {
            reveal_line(&editor, line, window);
        }
        self.editor = Some((editor, wrap));
    }

    fn decode_picture(&self) -> Option<Arc<Image>> {
        let Loaded::Ready(result) = &self.result else {
            return None;
        };
        match &result.content {
            FilePreviewContent::Image { mime_type, base64 } => {
                rows::decode_image(mime_type, base64)
            }
            FilePreviewContent::Text {
                text,
                truncated: false,
                ..
            } if self.path.to_ascii_lowercase().ends_with(".svg") => Some(Arc::new(
                Image::from_bytes(ImageFormat::Svg, text.clone().into_bytes()),
            )),
            _ => None,
        }
    }
}

/// Selects line `line` (from 1) and brings it near the middle, once the view has been laid out.
/// The view only scrolls as far as it must, so it is first sent some lines further down, which a
/// frame later leaves those lines below the one wanted.
fn reveal_line(editor: &Entity<EditorState>, line: u32, window: &mut Window) {
    /// Lines kept in view below the one pointed at.
    const BELOW: usize = 12;
    let editor = editor.downgrade();
    window.on_next_frame(move |window, cx| {
        let Ok((selected, below)) = editor.update(cx, |state, cx| {
            let text = state.value();
            let before = line.saturating_sub(1) as usize;
            let length = |skip: usize, take: usize| -> usize {
                text.split_inclusive('\n')
                    .skip(skip)
                    .take(take)
                    .map(str::len)
                    .sum()
            };
            let start = length(0, before);
            let end = start + text[start..start + length(before, 1)].trim_end().len();
            let below = start + length(before, BELOW);
            state.set_selected_range(below..below, cx);
            (start..end, below)
        }) else {
            return;
        };
        window.on_next_frame(move |_, cx| {
            let _ = editor.update(cx, |state, cx| {
                // Unless the reader has already moved on.
                if state.selected_range() == (below..below) {
                    state.set_selected_range(selected, cx);
                }
            });
        });
    });
}
pub struct Drawer {
    model: Entity<Model>,
    changes: Changes,
    raw: Option<Raw>,
    preview: Option<Preview>,
    child: Option<Entity<TimelineView>>,
    /// The linked session's pending requests, which its timeline leaves out.
    child_requests: Option<Entity<RequestDock>>,
    side_input: Option<(String, Entity<TextareaState>, Subscription)>,
    side_scroll: ScrollHandle,
    markdown: MarkdownCache,
    drawer: Option<RightDrawer>,
    _observe: Subscription,
    _events: Subscription,
}

impl Drawer {
    pub fn new(model: Entity<Model>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe_in(&model, window, |this, _, window, cx| this.sync(window, cx));
        let events = cx.subscribe_in(&model, window, |this, _, event, window, cx| {
            if let ModelEvent::FocusSide(thread) = event {
                this.focus_side(thread, window, cx);
            }
        });
        let mut this = Self {
            model,
            changes: Changes::default(),
            raw: None,
            preview: None,
            child: None,
            child_requests: None,
            side_input: None,
            side_scroll: ScrollHandle::new(),
            markdown: MarkdownCache::default(),
            drawer: None,
            _observe: observe,
            _events: events,
        };
        this.sync(window, cx);
        this
    }

    fn thread_id(&self, cx: &App) -> Option<String> {
        self.model.read(cx).store.route.thread().map(str::to_owned)
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.model.read(cx).store.right_drawer.clone();
        if next != self.drawer {
            if let Some(RightDrawer::Child { thread, .. }) = &self.drawer {
                self.release(thread.clone(), cx);
                self.child = None;
                self.child_requests = None;
            }
            self.drawer = next.clone();
            match &next {
                Some(RightDrawer::Child { thread, .. }) => {
                    let id = thread.clone();
                    self.model
                        .update(cx, |model, cx| model.act(cx, |store| store.retain(&id)));
                    self.child = Some(cx.new(|cx| {
                        TimelineView::new(self.model.clone(), id.clone(), false, window, cx)
                    }));
                    self.child_requests =
                        Some(cx.new(|cx| RequestDock::new(self.model.clone(), id.clone(), cx)));
                }
                Some(RightDrawer::Preview { cwd, path, line }) => {
                    self.load_preview(cwd.clone(), path.clone(), line.is_some(), cx)
                }
                Some(RightDrawer::Changes) => {
                    self.changes = Changes::default();
                }
                _ => {}
            }
        }
        match &self.drawer {
            Some(RightDrawer::Changes) => self.sync_changes(cx),
            Some(RightDrawer::Raw) => self.sync_raw(cx),
            Some(RightDrawer::Side) => self.sync_side(window, cx),
            _ => {}
        }
        cx.notify();
    }

    fn release(&mut self, id: String, cx: &mut Context<Self>) {
        self.model
            .update(cx, |model, cx| model.act(cx, |store| store.release(&id)));
    }

    fn cwd(&self, cx: &App) -> Option<String> {
        let id = self.thread_id(cx)?;
        let store = &self.model.read(cx).store;
        store
            .threads
            .get(&id)
            .or_else(|| store.open.get(&id).map(|o| &o.summary))?
            .cwd
            .clone()
            .filter(|c| !c.is_empty())
    }

    fn sync_changes(&mut self, cx: &mut Context<Self>) {
        let cwd = self.cwd(cx).unwrap_or_default();
        if cwd != self.changes.cwd {
            self.changes = Changes {
                cwd: cwd.clone(),
                ..Changes::default()
            };
            if !cwd.is_empty() {
                self.refresh_status(cx);
            }
        }
    }

    fn refresh_status(&mut self, cx: &mut Context<Self>) {
        let cwd = self.changes.cwd.clone();
        self.changes.diffs.clear();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| store.refresh_git_status(&cwd))
        });
    }

    fn toggle_file(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.changes.expanded.remove(&path) {
            self.changes.expanded.insert(path.clone());
            if !self.changes.diffs.contains_key(&path) {
                self.load_diff(path, cx);
            }
        }
        cx.notify();
    }

    fn load_diff(&mut self, path: String, cx: &mut Context<Self>) {
        self.changes.diffs.insert(path.clone(), Loaded::Loading);
        let cwd = self.changes.cwd.clone();
        let receiver = self.model.update(cx, |model, cx| {
            model.ask::<GitDiffResult>(
                cx,
                "workspace.gitDiff",
                serde_json::json!({"cwd": cwd, "path": path}),
            )
        });
        cx.spawn(async move |this, cx| {
            let result = receiver.await;
            let _ = this.update(cx, |this, cx| {
                let loaded = match result {
                    Ok(Ok(diff)) => Loaded::Ready(diff),
                    Ok(Err(error)) => Loaded::Failed(error.message),
                    Err(_) => Loaded::Failed("Connection lost".into()),
                };
                this.changes.diffs.insert(path, loaded);
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_raw(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.thread_id(cx) else {
            return;
        };
        let stamp = self
            .model
            .read(cx)
            .store
            .open
            .get(&id)
            .map_or(0, |o| o.items.len() * 4 + o.summary.status as usize);
        let fresh = self.raw.as_ref().is_none_or(|raw| raw.thread != id);
        if !fresh && self.raw.as_ref().is_some_and(|raw| raw.stamp == stamp) {
            return;
        }
        match &mut self.raw {
            Some(raw) if raw.thread == id => raw.stamp = stamp,
            _ => {
                self.raw = Some(Raw {
                    thread: id.clone(),
                    stamp,
                    entries: Loaded::Loading,
                    filter: None,
                })
            }
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(150))
                .await;
            let _ = this.update(cx, |this, cx| this.load_raw(cx));
        })
        .detach();
    }

    fn load_raw(&mut self, cx: &mut Context<Self>) {
        let Some(thread) = self.raw.as_ref().map(|r| r.thread.clone()) else {
            return;
        };
        let receiver = self.model.update(cx, |model, cx| {
            model.ask::<ThreadRawResult>(
                cx,
                "threads.raw",
                serde_json::json!({"threadId": thread, "limit": 2000}),
            )
        });
        cx.spawn(async move |this, cx| {
            let result = receiver.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(raw) = &mut this.raw {
                    raw.entries = match result {
                        Ok(Ok(result)) => Loaded::Ready(result.entries),
                        Ok(Err(error)) => Loaded::Failed(error.message),
                        Err(_) => Loaded::Failed("Connection lost".into()),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn load_preview(&mut self, cwd: String, path: String, source: bool, cx: &mut Context<Self>) {
        self.preview = Some(Preview {
            cwd: cwd.clone(),
            path: path.clone(),
            result: Loaded::Loading,
            source,
            picture: None,
            editor: None,
        });
        let receiver = self.model.update(cx, |model, cx| {
            model.ask::<WorkspaceFileResult>(
                cx,
                "workspace.readFile",
                serde_json::json!({"cwd": cwd, "path": path}),
            )
        });
        cx.spawn(async move |this, cx| {
            let result = receiver.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(preview) = &mut this.preview {
                    preview.result = match result {
                        Ok(Ok(result)) => Loaded::Ready(result),
                        Ok(Err(error)) => Loaded::Failed(error.message),
                        Err(_) => Loaded::Failed("Connection lost".into()),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn sync_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.thread_id(cx) else {
            return;
        };
        let draft = self
            .model
            .read(cx)
            .store
            .side_drafts
            .get(&id)
            .cloned()
            .unwrap_or_default();
        let keep = self.side_input.as_ref().is_some_and(|(t, _, _)| *t == id);
        if !keep {
            let store = &self.model.read(cx).store;
            let placeholder = store.tr("side.placeholder");
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(1, 6)
                    .submit_on_enter(true)
                    .placeholder(placeholder)
                    .default_value(draft)
            });
            let subscription =
                cx.subscribe_in(
                    &input,
                    window,
                    |this, input, event, window, cx| match event {
                        InputEvent::Change => {
                            let text = input.read(cx).value().to_string();
                            if let Some(id) = this.thread_id(cx) {
                                this.model.update(cx, |model, cx| {
                                    model.act(cx, |store| store.set_side_draft(&id, text))
                                });
                            }
                        }
                        InputEvent::PressEnter { shift: false, .. } => this.ask_side(window, cx),
                        _ => {}
                    },
                );
            input.update(cx, |input, cx| input.focus(window, cx));
            self.side_input = Some((id, input, subscription));
        } else if let Some((_, input, _)) = &self.side_input
            && input.read(cx).value().as_ref() != draft
        {
            input.update(cx, |input, cx| input.set_value(draft, window, cx));
        }
        self.side_scroll.scroll_to_bottom();
    }

    fn focus_side(&mut self, thread: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, input, _)) = &self.side_input else {
            return;
        };
        if id != thread {
            return;
        }
        let input = input.clone();
        // After the box has taken the quoted draft.
        window.defer(cx, move |window, cx| {
            input.update(cx, |input, cx| {
                input.focus(window, cx);
                let end = input.text().len();
                input.set_selected_range(end..end, cx);
            });
        });
    }

    fn ask_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, input, _)) = &self.side_input else {
            return;
        };
        let (id, question) = (id.clone(), input.read(cx).value().trim().to_string());
        let pending = self
            .model
            .read(cx)
            .store
            .side_questions
            .get(&id)
            .is_some_and(|q| q.iter().any(|q| q.error.is_none()));
        if question.is_empty() || pending || !self.model.read(cx).store.can_ask_side(&id) {
            return;
        }
        input.update(cx, |input, cx| input.set_value("", window, cx));
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.set_side_draft(&id, String::new());
                store.ask_side(&id, &question);
            })
        });
    }

    // --- views ----------------------------------------------------------------------------------

    fn frame(
        &self,
        title: AnyElement,
        actions: Vec<AnyElement>,
        controls: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let close = self.model.read(cx).store.tr("common.close");
        let model = self.model.clone();
        let buttons = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(dp(6.))
            .occlude()
            .children(actions)
            .child(
                widgets::icon_button("close-drawer", "x", close, cx).on_click(move |_, _, cx| {
                    model.update(cx, |model, cx| model.act(cx, |store| store.close_drawer()));
                }),
            );
        div().size_full().flex().flex_col().child(
            chrome::drag_region(
                div()
                    .h(dp(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(dp(6.))
                    .pl(dp(12.))
                    .pr(dp(8. + controls))
                    .border_b_1()
                    .border_color(theme::color(cx, "border")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .child(buttons),
        )
    }

    fn changes_view(&mut self, controls: f32, cx: &mut Context<Self>) -> AnyElement {
        let model = self.model.read(cx);
        let store = &model.store;
        let cwd = self.changes.cwd.clone();
        let status = store.git_status.get(&cwd).cloned();
        let error = store.git_status_errors.get(&cwd).cloned();
        let title = store.tr("changes.title").to_owned();
        let refresh = store.tr("changes.refresh");
        let resumable = self
            .thread_id(cx)
            .and_then(|id| store.threads.get(&id).map(|t| t.resumable))
            .unwrap_or(false);
        let edited = self
            .thread_id(cx)
            .and_then(|id| store.open.get(&id))
            .map(|t| edited_files(&t.items))
            .unwrap_or_default();
        let muted = theme::color(cx, "mutedForeground");
        let texts = (
            store.tr("changes.noFolder"),
            store.tr("changes.clean"),
            store.tr("changes.cleanEdited"),
            store.trv(
                "changes.workingTree",
                &[(
                    "n",
                    &status.as_ref().map_or(0, |s| s.files.len()).to_string(),
                )],
            ),
            store.tr("changes.notRepo"),
            store.tr("changes.notRepoEmpty"),
        );
        let diffable: Vec<String> = status
            .as_ref()
            .filter(|s| s.is_repo)
            .map(|s| s.files.iter().map(|f| f.path.clone()).collect())
            .unwrap_or_default();
        let mut actions = Vec::new();
        if diffable.len() >= 2 {
            let all_open = diffable.iter().all(|p| self.changes.expanded.contains(p));
            let (icon, label) = if all_open {
                ("chevrons-down-up", store.tr("changes.collapseAll"))
            } else {
                ("chevrons-up-down", store.tr("changes.expandAll"))
            };
            actions.push(
                widgets::icon_button("expand-changes", icon, label, cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if all_open {
                            this.changes.expanded.clear();
                            cx.notify();
                            return;
                        }
                        for path in &diffable {
                            if !this.changes.expanded.contains(path) {
                                this.toggle_file(path.clone(), cx);
                            }
                        }
                    }))
                    .into_any_element(),
            );
        }
        actions.push(
            widgets::icon_button("refresh-changes", "refresh-cw", refresh, cx)
                .loading(store.git_status_loading(&cwd))
                .disabled(cwd.is_empty())
                .on_click(cx.listener(|this, _, _, cx| this.refresh_status(cx)))
                .into_any_element(),
        );
        let branch = status.as_ref().and_then(|s| s.branch.clone());
        let title = div()
            .flex()
            .gap(dp(8.))
            .child(title)
            .when_some(branch, |d, b| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .font_family(rows::mono(cx))
                        .child(b),
                )
            })
            .into_any_element();
        let mut body = div().flex().flex_col().gap(dp(2.)).p(dp(8.));
        let note = |text: String| div().p(dp(8.)).text_sm().text_color(muted).child(text);
        if let Some(error) = error {
            body = body.child(
                div()
                    .p(dp(8.))
                    .text_sm()
                    .text_color(theme::color(cx, "errorForeground"))
                    .child(error),
            );
        }
        if cwd.is_empty() {
            body = body.child(note(texts.0.into()));
        } else if let Some(status) = &status {
            if status.is_repo && !status.files.is_empty() {
                body = body.child(note(texts.3.clone()));
                for file in &status.files {
                    let letter = match file.status.as_str() {
                        "modified" => ("M", "warningForeground"),
                        "added" => ("A", "successForeground"),
                        "deleted" => ("D", "errorForeground"),
                        "renamed" => ("R", "infoForeground"),
                        "untracked" => ("U", "successForeground"),
                        _ => ("?", "mutedForeground"),
                    };
                    let full = status.root.as_ref().map_or_else(
                        || file.path.clone(),
                        |root| {
                            Path::new(root)
                                .join(&file.path)
                                .to_string_lossy()
                                .into_owned()
                        },
                    );
                    body = body.child(self.file_row(
                        &file.path,
                        &full,
                        Some(letter),
                        file.additions.map(u64::from),
                        file.deletions.map(u64::from),
                        true,
                        resumable,
                        cx,
                    ));
                }
            } else {
                body = body.child(note(
                    if !status.is_repo {
                        texts.4
                    } else if edited.is_empty() {
                        texts.1
                    } else {
                        texts.2
                    }
                    .into(),
                ));
                if !status.is_repo && edited.is_empty() {
                    body = body.child(note(texts.5.into()));
                }
                for file in &edited {
                    body = body.child(self.file_row(
                        &file.path,
                        &file.path,
                        None,
                        Some(file.added),
                        Some(file.removed),
                        false,
                        resumable,
                        cx,
                    ));
                }
            }
        } else {
            body = body.child(div().p(dp(16.)).child(Spinner::new()));
        }
        self.frame(title, actions, controls, cx)
            .child(
                div()
                    .id("changes-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn file_row(
        &mut self,
        path: &str,
        full: &str,
        letter: Option<(&'static str, &'static str)>,
        added: Option<u64>,
        removed: Option<u64>,
        diffable: bool,
        resumable: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = &self.model.read(cx).store;
        let mention = store.tr("changes.mentionFile");
        let copy = store.tr("open.copyPath");
        let labels = (
            store.tr("changes.binary"),
            store.tr("changes.noText"),
            store.tr("changes.truncated"),
        );
        let muted = theme::color(cx, "mutedForeground");
        let open = self.changes.expanded.contains(path);
        let name = basename(path).to_owned();
        let directory = path[..path.len().saturating_sub(name.len())].to_owned();
        let group = SharedString::from(format!("change:{path}"));
        let toggle = path.to_owned();
        let cwd = self.changes.cwd.clone();
        let relative = relative_to_cwd(full, &cwd);
        let thread = self.thread_id(cx);
        let (mention_model, mention_path) = (self.model.clone(), relative.clone());
        let (copy_model, copy_path) = (self.model.clone(), full.to_owned());
        let local = store.host.is_none() && !cwd.is_empty();
        let open_label = store.tr(if local {
            "open.editor"
        } else {
            "open.copyPath"
        });
        let (open_model, open_cwd, open_path) = (self.model.clone(), cwd.clone(), full.to_owned());
        let full_path = SharedString::from(full.to_owned());
        let row = div()
            .id(ElementId::Name(format!("file:{path}").into()))
            .group(group.clone())
            .flex()
            .items_center()
            .gap(dp(6.))
            .px(dp(6.))
            .py(dp(4.))
            .rounded(dp(6.))
            .text_xs()
            .hover(|s| s.bg(theme::color(cx, "accent")))
            .when(diffable, |d| {
                d.cursor_pointer().child(widgets::icon(
                    if open {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    12.,
                    muted,
                ))
            })
            .when_some(letter, |d, (letter, role)| {
                d.child(
                    div()
                        .w(dp(12.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::color(cx, role))
                        .child(letter),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(muted)
                            .child(directory),
                    )
                    .child(div().flex_none().child(name)),
            )
            .child(
                div()
                    .flex()
                    .gap(dp(2.))
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .when(resumable, |d| {
                        d.child(
                            widgets::icon_button_xs(
                                SharedString::from(format!("mention:{path}")),
                                "at-sign",
                                mention,
                                cx,
                            )
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let Some(id) = thread.clone() else { return };
                                let path = mention_path.clone();
                                mention_model.update(cx, |model, cx| {
                                    cx.emit(ModelEvent::FocusComposer(id.clone()));
                                    model.act(cx, |store| {
                                        store.update_draft(&id, |draft| {
                                            if !draft.text.is_empty()
                                                && !draft.text.ends_with(char::is_whitespace)
                                            {
                                                draft.text.push(' ');
                                            }
                                            draft.text.push_str(&format!("@{path} "));
                                            if !draft.mentioned.contains(&path) {
                                                draft.mentioned.push(path.clone());
                                            }
                                        });
                                    })
                                });
                            }),
                        )
                    })
                    .child(
                        widgets::icon_button_xs(
                            SharedString::from(format!("copy-path:{path}")),
                            "copy",
                            copy,
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            app_actions::copy(&copy_model, &copy_path, cx)
                        }),
                    )
                    .child(
                        widgets::icon_button_xs(
                            SharedString::from(format!("open:{path}")),
                            if local {
                                "square-arrow-out-up-right"
                            } else {
                                "copy"
                            },
                            open_label,
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            if !local {
                                return app_actions::copy(&open_model, &open_path, cx);
                            }
                            open_model.update(cx, |model, cx| {
                                model.act(cx, |store| {
                                    store.open_external(
                                        &open_cwd,
                                        OpenTarget::Editor,
                                        Some(&open_path),
                                        None,
                                    )
                                })
                            });
                        }),
                    ),
            )
            .when(added.is_some() || removed.is_some(), |d| {
                d.child(rows::diff_counts(
                    added.unwrap_or(0),
                    removed.unwrap_or(0),
                    cx,
                ))
            })
            .when(diffable, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| this.toggle_file(toggle.clone(), cx)))
            });
        let row = widgets::with_tooltip(row, full_path);
        let body = (diffable && open).then(|| match self.changes.diffs.get(path) {
            Some(Loaded::Ready(diff)) => {
                if diff.binary {
                    div()
                        .p(dp(8.))
                        .text_xs()
                        .text_color(muted)
                        .child(labels.0)
                        .into_any_element()
                } else {
                    let content = ToolContent::Diff {
                        path: diff.path.clone(),
                        old_text: diff.old_text.clone(),
                        new_text: diff.new_text.clone(),
                        unified: diff.diff.clone(),
                    };
                    if code::diff(&content).lines.is_empty() {
                        div()
                            .p(dp(8.))
                            .text_xs()
                            .text_color(muted)
                            .child(labels.1)
                            .into_any_element()
                    } else {
                        div()
                            .child(code::diff_block(
                                &format!("git:{path}"),
                                &content,
                                None,
                                &self.model,
                                true,
                                None,
                                cx,
                            ))
                            .when(diff.truncated, |d| {
                                d.child(div().text_xs().text_color(muted).child(labels.2))
                            })
                            .into_any_element()
                    }
                }
            }
            Some(Loaded::Failed(error)) => div()
                .p(dp(8.))
                .text_xs()
                .text_color(theme::color(cx, "errorForeground"))
                .child(error.clone())
                .into_any_element(),
            _ => div()
                .p(dp(8.))
                .child(Spinner::new().small())
                .into_any_element(),
        });
        div()
            .flex()
            .flex_col()
            .child(row)
            .children(body)
            .into_any_element()
    }

    fn children_view(&mut self, parent: &str, controls: f32, cx: &mut Context<Self>) -> AnyElement {
        let model = self.model.read(cx);
        let store = &model.store;
        let mut children: Vec<verre_proto::ThreadSummary> = store
            .threads
            .values()
            .filter(|t| t.parent.as_ref().is_some_and(|p| p.thread_id == parent))
            .cloned()
            .collect();
        children.sort_by_key(|t| t.created_at);
        let reported = store
            .threads
            .get(parent)
            .map_or(0, |t| t.child_count as usize);
        let count = children.len().max(reported);
        let title = store.trv("drawer.children", &[("n", &count.to_string())]);
        let empty = store.tr("drawer.noChildren");
        let muted = theme::color(cx, "mutedForeground");
        let items = store
            .open
            .get(parent)
            .map(|t| t.items.as_slice())
            .unwrap_or_default();
        let failure = store.tr("item.launchFailed");
        let rows: Vec<AnyElement> = children
            .iter()
            .map(|child| {
                let call = launch_of(items, &child.id);
                let confidence = child
                    .parent
                    .as_ref()
                    .filter(|p| p.call_id.is_none())
                    .map(|p| {
                        store.tr(match p.confidence {
                            verre_proto::LinkConfidence::Exact => "drawer.link.exact",
                            verre_proto::LinkConfidence::Prompt => "drawer.link.prompt",
                            verre_proto::LinkConfidence::Heuristic => "drawer.link.heuristic",
                        })
                    });
                // An idle session says nothing about how it ended, so the call that started
                // it decides.
                let mark = |name: &str, role: &str| {
                    widgets::icon(name, 14., theme::color(cx, role)).into_any_element()
                };
                let outcome = match (&call, child.status) {
                    (Some((ToolStatus::Failed, code)), _) => {
                        let label = match code {
                            Some(code) => format!(
                                "{failure} · {}",
                                store.trv("item.exitCode", &[("code", &code.to_string())])
                            ),
                            None => failure.to_owned(),
                        };
                        Some(
                            widgets::with_tooltip(
                                div()
                                    .id(ElementId::Name(format!("outcome:{}", child.id).into()))
                                    .child(mark("circle-alert", "error")),
                                label,
                            )
                            .into_any_element(),
                        )
                    }
                    (_, ThreadStatus::Error) => Some(mark("circle-alert", "error")),
                    (Some((ToolStatus::Cancelled, _)), _) => {
                        Some(mark("circle-dashed", "mutedForeground"))
                    }
                    (_, status) if thread_state::is_busy(status) => {
                        Some(Spinner::new().xsmall().into_any_element())
                    }
                    (Some((ToolStatus::InProgress | ToolStatus::Pending, _)), _) => {
                        Some(Spinner::new().xsmall().into_any_element())
                    }
                    (Some((ToolStatus::Completed, _)), _) => Some(mark("circle-check", "success")),
                    _ => None,
                };
                let time = super::sidebar::ago(model, child.updated_at);
                let (model_entity, id, parent) =
                    (self.model.clone(), child.id.clone(), parent.to_owned());
                div()
                    .id(ElementId::Name(format!("child:{}", child.id).into()))
                    .flex()
                    .items_center()
                    .gap(dp(8.))
                    .px(dp(8.))
                    .py(dp(6.))
                    .rounded(dp(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::color(cx, "accent")))
                    .child(widgets::agent_icon(&child.agent_id, 14., cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(child.title.clone()),
                    )
                    .when_some(confidence, |d, c| {
                        d.child(div().text_xs().text_color(muted).child(c))
                    })
                    .children(outcome)
                    .child(div().text_xs().text_color(muted).child(time))
                    .on_click(move |_, _, cx| {
                        let (id, parent) = (id.clone(), parent.clone());
                        model_entity.update(cx, |model, cx| {
                            model.act(cx, |store| {
                                store.open_drawer(RightDrawer::Child {
                                    thread: id,
                                    from_parent: Some(parent),
                                })
                            })
                        });
                    })
                    .into_any_element()
            })
            .collect();
        let empty_row = rows
            .is_empty()
            .then(|| div().p(dp(8.)).text_sm().text_color(muted).child(empty));
        self.frame(title.into_any_element(), Vec::new(), controls, cx)
            .child(
                div()
                    .id("children-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(dp(8.))
                    .children(rows)
                    .children(empty_row),
            )
            .into_any_element()
    }

    fn child_view(
        &mut self,
        thread: &str,
        from_parent: Option<&str>,
        controls: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = &self.model.read(cx).store;
        let summary = store
            .threads
            .get(thread)
            .or_else(|| store.open.get(thread).map(|o| &o.summary))
            .cloned();
        let back = store.tr("drawer.backToList");
        let full = store.tr("drawer.openFull");
        let fallback = store.tr("drawer.child");
        let title = div()
            .flex()
            .items_center()
            .gap(dp(6.))
            .when_some(summary.as_ref(), |d, s| {
                d.child(widgets::agent_icon(&s.agent_id, 14., cx))
            })
            .child(
                div().truncate().child(
                    summary
                        .as_ref()
                        .map_or_else(|| fallback.to_owned(), |s| s.title.clone()),
                ),
            )
            .when(
                summary
                    .as_ref()
                    .is_some_and(|s| thread_state::is_busy(s.status)),
                |d| d.child(Spinner::new().xsmall()),
            )
            .into_any_element();
        let mut actions = Vec::new();
        if let Some(parent) = from_parent {
            let (model, parent) = (self.model.clone(), parent.to_owned());
            actions.push(
                widgets::icon_button("back-children", "arrow-left", back, cx)
                    .on_click(move |_, _, cx| {
                        let parent = parent.clone();
                        model.update(cx, |model, cx| {
                            model.act(cx, |store| {
                                store.open_drawer(RightDrawer::Children { parent })
                            })
                        });
                    })
                    .into_any_element(),
            );
        }
        let (model, id) = (self.model.clone(), thread.to_owned());
        actions.push(
            Button::new("open-full")
                .ghost()
                .small()
                .label(full)
                .on_click(move |_, _, cx| {
                    let id = id.clone();
                    model.update(cx, |model, cx| {
                        model.act(cx, |store| {
                            store.close_drawer();
                            store.navigate(Route::Thread(id), false);
                        })
                    });
                })
                .into_any_element(),
        );
        self.frame(title, actions, controls, cx)
            .child(div().flex_1().min_h_0().children(self.child.clone()))
            .child(
                div()
                    .flex_none()
                    .px(dp(12.))
                    .children(self.child_requests.clone()),
            )
            .into_any_element()
    }

    fn side_view(&mut self, controls: f32, cx: &mut Context<Self>) -> AnyElement {
        let Some(id) = self.thread_id(cx) else {
            return div().into_any_element();
        };
        let store = &self.model.read(cx).store;
        let title = store.tr("side.title").to_owned();
        let clear = store.tr("side.clear");
        let empty = store.tr("side.empty");
        let ask = store.tr("side.ask");
        let answers = store
            .open
            .get(&id)
            .map(|o| o.side_answers.clone())
            .unwrap_or_default();
        let questions = store.side_questions.get(&id).cloned().unwrap_or_default();
        let pending = questions.iter().any(|q| q.error.is_none());
        let supported = store.can_ask_side(&id);
        let agent = store
            .threads
            .get(&id)
            .and_then(|t| store.agents.iter().find(|a| a.id == t.agent_id));
        let separate = agent
            .filter(|a| !a.capabilities.side_question_history)
            .map(|a| store.trv("side.separate", &[("agent", &a.name)]));
        let muted = theme::color(cx, "mutedForeground");
        let surface = theme::color(cx, "messageSurface");
        let bubble = |text: String| {
            div().flex().justify_end().child(
                div()
                    .max_w(relative(0.85))
                    .rounded(dp(14.))
                    .px(dp(12.))
                    .py(dp(8.))
                    .bg(surface)
                    .child(text),
            )
        };
        let links = Links {
            model: self.model.clone(),
            cwd: None,
        };
        let mut body = div().flex().flex_col().gap(dp(10.)).p(dp(12.)).text_sm();
        if answers.is_empty() && questions.is_empty() {
            body = body.child(div().text_color(muted).child(empty));
        }
        for answer in &answers {
            let source = Source {
                agent: false,
                files: Files::Absolute,
            };
            let parsed =
                self.markdown
                    .parsed(&format!("side:{}", answer.id), &answer.answer, source, cx);
            body = body
                .child(bubble(answer.question.clone()))
                .child(super::markdown::view(&parsed, &links, cx));
        }
        for question in &questions {
            body = body.child(bubble(question.question.clone()));
            body = body.child(match &question.error {
                Some(error) => div()
                    .text_color(theme::color(cx, "errorForeground"))
                    .child(error.clone())
                    .into_any_element(),
                None => Spinner::new().small().into_any_element(),
            });
        }
        if let Some(separate) = separate.filter(|_| !answers.is_empty()) {
            body = body.child(div().text_xs().text_color(muted).child(separate));
        }
        let has_content = !answers.is_empty() || !questions.is_empty();
        let mut actions = Vec::new();
        if has_content {
            let (model, id) = (self.model.clone(), id.clone());
            actions.push(
                Button::new("clear-side")
                    .ghost()
                    .small()
                    .label(clear)
                    .disabled(pending)
                    .on_click(move |_, _, cx| {
                        let id = id.clone();
                        model.update(cx, |model, cx| model.act(cx, |store| store.clear_side(&id)));
                    })
                    .into_any_element(),
            );
        }
        let input = self.side_input.as_ref().map(|(_, input, _)| input.clone());
        self.frame(title.into_any_element(), actions, controls, cx)
            .child(
                div()
                    .id("side-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.side_scroll)
                    .child(body),
            )
            .children(input.map(|input| {
                div()
                    .flex()
                    .items_end()
                    .gap(dp(6.))
                    .p(dp(8.))
                    .border_t_1()
                    .border_color(theme::color(cx, "border"))
                    .child(
                        div()
                            .flex_1()
                            .child(Textarea::new(&input).disabled(!supported)),
                    )
                    .child(
                        Button::new("ask-side")
                            .primary()
                            .small()
                            .icon(widgets::lucide("arrow-up"))
                            .tooltip(ask)
                            .disabled(!supported || pending)
                            .on_click(cx.listener(|this, _, window, cx| this.ask_side(window, cx))),
                    )
            }))
            .into_any_element()
    }

    fn raw_view(&mut self, controls: f32, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let title = store.tr("raw.title").to_owned();
        let subtitle = store.tr("raw.subtitle");
        let refresh = store.tr("raw.refresh");
        let copy_all = store.tr("raw.copyAll");
        let copy_line = store.tr("common.copy");
        let all = store.tr("raw.filterAll");
        let empty = store.tr("raw.empty");
        let dropped = store.tr("raw.dropped");
        let directions = [
            (
                RawDirection::Spawn,
                store.tr("raw.dir.spawn"),
                "infoForeground",
            ),
            (
                RawDirection::Sent,
                store.tr("raw.dir.sent"),
                "successForeground",
            ),
            (
                RawDirection::Received,
                store.tr("raw.dir.received"),
                "foreground",
            ),
            (
                RawDirection::Stderr,
                store.tr("raw.dir.stderr"),
                "warningForeground",
            ),
        ];
        let filter = self.raw.as_ref().and_then(|r| r.filter);
        let (entries, loading, error) = match self.raw.as_ref().map(|r| &r.entries) {
            Some(Loaded::Ready(entries)) => (entries.clone(), false, None),
            Some(Loaded::Failed(error)) => (Vec::new(), false, Some(error.clone())),
            _ => (Vec::new(), true, None),
        };
        let truncated = entries
            .first()
            .is_some_and(|e| e.direction != RawDirection::Spawn);
        let filtered: Vec<RawEntry> = entries
            .into_iter()
            .filter(|e| filter.is_none_or(|f| e.direction == f))
            .collect();
        let count = store.trv("raw.entries", &[("n", &filtered.len().to_string())]);
        let muted = theme::color(cx, "mutedForeground");
        let export: Vec<String> = filtered
            .iter()
            .filter_map(|e| serde_json::to_string(e).ok())
            .collect();
        let (copy_model, export) = (self.model.clone(), export.join("\n"));
        let actions = vec![
            widgets::icon_button("raw-refresh", "refresh-cw", refresh, cx)
                .on_click(cx.listener(|this, _, _, cx| this.load_raw(cx)))
                .into_any_element(),
            widgets::icon_button("raw-copy", "copy", copy_all, cx)
                .disabled(filtered.is_empty())
                .on_click(move |_, _, cx| app_actions::copy(&copy_model, &export, cx))
                .into_any_element(),
        ];
        let mut chips = div()
            .flex()
            .items_center()
            .gap(dp(4.))
            .px(dp(8.))
            .py(dp(4.));
        for (value, label) in
            std::iter::once((None, all)).chain(directions.iter().map(|(d, l, _)| (Some(*d), *l)))
        {
            chips = chips.child(
                Button::new(SharedString::from(format!("raw-filter:{label}")))
                    .xsmall()
                    .map(|b| {
                        if filter == value {
                            b.secondary()
                        } else {
                            b.ghost()
                        }
                    })
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(raw) = &mut this.raw {
                            raw.filter = value;
                            cx.notify();
                        }
                    })),
            );
        }
        chips = chips
            .child(div().flex_1())
            .child(div().text_xs().text_color(muted).child(count));
        let lines: Vec<AnyElement> = filtered
            .iter()
            .rev()
            .take(2000)
            .rev()
            .enumerate()
            .map(|(index, entry)| {
                let (_, label, role) = directions
                    .iter()
                    .find(|(d, _, _)| *d == entry.direction)
                    .copied()
                    .unwrap_or((RawDirection::Sent, "", "foreground"));
                let time = chrono::DateTime::from_timestamp_millis(entry.ts)
                    .map(|d| {
                        d.with_timezone(&chrono::Local)
                            .format("%H:%M:%S%.3f")
                            .to_string()
                    })
                    .unwrap_or_default();
                let (model, line) = (self.model.clone(), entry.text.clone());
                let group = SharedString::from(format!("raw-row:{index}"));
                div()
                    .group(group.clone())
                    .relative()
                    .flex()
                    .gap(dp(6.))
                    .px(dp(8.))
                    .py(dp(2.))
                    .hover(|s| s.bg(theme::color(cx, "accent")))
                    .text_size(rems(11. / 16.))
                    .font_family(rows::mono(cx))
                    .child(div().flex_none().text_color(muted).child(time))
                    .child(
                        div()
                            .flex_none()
                            .w(dp(44.))
                            .text_color(theme::color(cx, role))
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(gpui_kit::base::SelectableText::new(
                                ("raw-line", index),
                                entry.text.clone(),
                            )),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .right(dp(4.))
                            .invisible()
                            .group_hover(group, |s| s.visible())
                            .child(
                                widgets::icon_button_xs(
                                    ("raw-copy-line", index),
                                    "copy",
                                    copy_line,
                                    cx,
                                )
                                .on_click(move |_, _, cx| app_actions::copy(&model, &line, cx)),
                            ),
                    )
                    .into_any_element()
            })
            .collect();
        let scroll = div()
            .id("raw-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .when(loading, |d| d.child(div().p(dp(16.)).child(Spinner::new())))
            .when_some(error, |d, e| {
                d.child(
                    div()
                        .p(dp(8.))
                        .text_sm()
                        .text_color(theme::color(cx, "errorForeground"))
                        .child(e),
                )
            })
            .when(!loading && lines.is_empty(), |d| {
                d.child(div().p(dp(8.)).text_sm().text_color(muted).child(empty))
            })
            .when(truncated, |d| {
                d.child(div().p(dp(8.)).text_xs().text_color(muted).child(dropped))
            })
            .children(lines);
        let title = div()
            .flex()
            .flex_col()
            .child(div().truncate().child(title))
            .child(
                div()
                    .truncate()
                    .text_xs()
                    .font_weight(FontWeight::NORMAL)
                    .text_color(muted)
                    .child(subtitle),
            )
            .into_any_element();
        self.frame(title, actions, controls, cx)
            .child(chips)
            .child(scroll)
            .into_any_element()
    }

    /// A previewed picture, opening over the window under its file name.
    fn preview_picture(&self, picture: Arc<Image>, name: &str) -> AnyElement {
        let (model, name, shown) = (self.model.clone(), name.to_owned(), picture.clone());
        div()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("preview-picture")
                    .max_w_full()
                    .cursor_pointer()
                    .child(img(picture).max_w_full().max_h(dp(560.)).rounded(dp(8.)))
                    .on_click(move |_, _, cx| {
                        lightbox::show(&model, shown.clone(), Some(name.clone()), cx)
                    }),
            )
            .into_any_element()
    }

    fn preview_view(
        &mut self,
        line: Option<u32>,
        controls: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let wrap = self.model.read(cx).store.ui.code_wrap;
        if let Some(preview) = &mut self.preview {
            if preview.picture.is_none() {
                preview.picture = preview.decode_picture();
            }
            preview.sync_editor(line, wrap, window, cx);
        }
        let Some(preview) = &self.preview else {
            return div().into_any_element();
        };
        let picture = preview.picture.clone();
        let store = &self.model.read(cx).store;
        let open = store.tr("open.editor");
        let reveal = store.tr("open.reveal");
        let local = store.host.is_none();
        let copy = store.tr("open.copyPath");
        let truncated_note = store.tr("preview.truncated");
        let failed = store.tr("preview.loadFailed");
        let retry = store.tr("common.retry");
        let source_label = store.tr("preview.rendered");
        let muted = theme::color(cx, "mutedForeground");
        let name = basename(&preview.path).to_owned();
        let (cwd, path, source) = (preview.cwd.clone(), preview.path.clone(), preview.source);
        let mut size = None;
        let mut resolved = None;
        // Markdown and SVG have a rendered view beside their source.
        let mut rendered_view = false;
        // The source view scrolls by itself, in the room the drawer leaves it.
        let source_view = preview
            .source_text(line)
            .and(preview.editor.as_ref())
            .map(|(editor, _)| editor.clone());
        let fills = source_view.is_some();
        let body = match &preview.result {
            Loaded::Loading => div().p(dp(16.)).child(Spinner::new()).into_any_element(),
            Loaded::Failed(error) => {
                let (cwd, path) = (cwd.clone(), path.clone());
                div()
                    .p(dp(16.))
                    .flex()
                    .flex_col()
                    .gap(dp(8.))
                    .text_sm()
                    .child(failed)
                    .child(div().text_color(muted).child(error.clone()))
                    .child(
                        div().child(
                            Button::new("retry")
                                .outline()
                                .small()
                                .label(retry)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.load_preview(cwd.clone(), path.clone(), source, cx)
                                })),
                        ),
                    )
                    .into_any_element()
            }
            Loaded::Ready(result) => {
                size = Some(bytes(result.size_bytes));
                resolved = Some(result.resolved_path.clone());
                match result.content.clone() {
                    FilePreviewContent::Text {
                        text,
                        language,
                        truncated,
                    } => {
                        let is_markdown =
                            language.as_deref() == Some("markdown") || path.ends_with(".md");
                        let is_svg = !truncated && picture.is_some();
                        rendered_view = is_markdown || is_svg;
                        let mut column = div().flex().flex_col().p(dp(12.));
                        if truncated {
                            column = column
                                .child(div().text_xs().text_color(muted).child(truncated_note));
                        }
                        if let Some(editor) = &source_view {
                            column = column.size_full().child(
                                div().flex_1().min_h_0().text_xs().child(
                                    Editor::new(editor)
                                        .readonly(true)
                                        .appearance(false)
                                        .bordered(false)
                                        .h(relative(1.)),
                                ),
                            );
                        } else if let Some(picture) = picture.clone().filter(|_| !source) {
                            column = column.child(self.preview_picture(picture, &name));
                        } else {
                            let links = Links {
                                model: self.model.clone(),
                                cwd: None,
                            };
                            let kind = Source {
                                agent: false,
                                files: Files::Absolute,
                            };
                            let parsed =
                                self.markdown
                                    .parsed(&format!("preview:{path}"), &text, kind, cx);
                            column = column
                                .text_sm()
                                .child(super::markdown::view(&parsed, &links, cx));
                        }
                        column.into_any_element()
                    }
                    FilePreviewContent::Image { .. } => div()
                        .p(dp(12.))
                        .children(
                            picture
                                .clone()
                                .map(|picture| self.preview_picture(picture, &name)),
                        )
                        .into_any_element(),
                    FilePreviewContent::Unsupported { reason } => div()
                        .p(dp(16.))
                        .text_sm()
                        .text_color(muted)
                        .child(reason)
                        .into_any_element(),
                    FilePreviewContent::Directory {} => {
                        let cwd = cwd.clone();
                        let path = path.clone();
                        let model = self.model.clone();
                        cx.defer(move |cx| {
                            model.update(cx, |model, cx| {
                                model.act(cx, |store| {
                                    store.open_external(
                                        &cwd,
                                        OpenTarget::Folder,
                                        Some(&path),
                                        None,
                                    );
                                    store.close_drawer();
                                })
                            });
                        });
                        div().into_any_element()
                    }
                    FilePreviewContent::Pdf {} => {
                        let (model, cwd, path) = (self.model.clone(), cwd.clone(), path.clone());
                        div()
                            .p(dp(16.))
                            .child(Button::new("open-pdf").outline().label(open).on_click(
                                move |_, _, cx| {
                                    let (cwd, path) = (cwd.clone(), path.clone());
                                    model.update(cx, |model, cx| {
                                        model.act(cx, |store| {
                                            store.open_external(
                                                &cwd,
                                                OpenTarget::Editor,
                                                Some(&path),
                                                None,
                                            )
                                        })
                                    });
                                },
                            ))
                            .into_any_element()
                    }
                }
            }
        };
        let mut actions = Vec::new();
        if rendered_view {
            actions.push(
                widgets::icon_button(
                    "toggle-source",
                    if source { "eye" } else { "code" },
                    source_label,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(preview) = &mut this.preview {
                        preview.source = !preview.source;
                        cx.notify();
                    }
                }))
                .into_any_element(),
            );
        }
        let (model_a, cwd_a, path_a) = (self.model.clone(), cwd.clone(), path.clone());
        actions.push(
            widgets::icon_button("open-editor", "square-arrow-out-up-right", open, cx)
                .on_click(move |_, _, cx| {
                    let (cwd, path) = (cwd_a.clone(), path_a.clone());
                    model_a.update(cx, |model, cx| {
                        model.act(cx, |store| {
                            store.open_external(&cwd, OpenTarget::Editor, Some(&path), line)
                        })
                    });
                })
                .into_any_element(),
        );
        if local {
            let (model, cwd, path) = (self.model.clone(), cwd.clone(), path.clone());
            actions.push(
                widgets::icon_button("reveal-preview", "folder-open", reveal, cx)
                    .on_click(move |_, _, cx| {
                        let (cwd, path) = (cwd.clone(), path.clone());
                        model.update(cx, |model, cx| {
                            model.act(cx, |store| {
                                store.open_external(&cwd, OpenTarget::Folder, Some(&path), None)
                            })
                        });
                    })
                    .into_any_element(),
            );
        }
        let (model_b, full) = (self.model.clone(), resolved.clone().unwrap_or(path.clone()));
        actions.push(
            widgets::icon_button("copy-preview-path", "copy", copy, cx)
                .on_click(move |_, _, cx| app_actions::copy(&model_b, &full, cx))
                .into_any_element(),
        );
        let title = div()
            .flex()
            .gap(dp(8.))
            .child(div().truncate().child(name))
            .when_some(size, |d, size| {
                d.child(div().text_xs().text_color(muted).child(size))
            })
            .into_any_element();
        self.frame(title, actions, controls, cx)
            .child(if fills {
                div().flex_1().min_h_0().child(body).into_any_element()
            } else {
                div()
                    .id("preview-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body)
                    .into_any_element()
            })
            .into_any_element()
    }

    fn body(&mut self, controls: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.drawer.clone() {
            Some(RightDrawer::Changes) => self.changes_view(controls, cx),
            Some(RightDrawer::Children { parent }) => self.children_view(&parent, controls, cx),
            Some(RightDrawer::Child {
                thread,
                from_parent,
            }) => self.child_view(&thread, from_parent.as_deref(), controls, cx),
            Some(RightDrawer::Side) => self.side_view(controls, cx),
            Some(RightDrawer::Raw) => self.raw_view(controls, cx),
            Some(RightDrawer::Preview { line, .. }) => {
                self.preview_view(line, controls, window, cx)
            }
            None => div().into_any_element(),
        }
    }
}

impl Render for Drawer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let controls = chrome::end_inset(chrome::Slot::Drawer, self.model.read(cx));
        self.body(controls, window, cx)
    }
}

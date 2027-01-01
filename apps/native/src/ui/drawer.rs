//! The right drawer: changes, linked sessions, side questions, raw log and file preview.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::base::input::{EditorLineNumberRenderer, InputEditorStyle};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Editor, EditorState, InputEvent, Textarea, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    format::{basename, bytes, relative_to_cwd, split_name},
    markdown::{FileTarget, Files, is_absolute_path, within},
    open_with::OpenWith,
    outline,
    store::{RightDrawer, Route, Store},
    thread_state,
    timeline::{changed_count, edited_files, listed_count},
};
use verre_proto::{
    Item, ItemKind, RawDirection, RawEntry, ThreadStatus, ToolContent, ToolStatus,
    rpc::{
        FilePreviewContent, GitDiffResult, GitFileChange, GitInside, GitStatusResult,
        PreviewProblem, ThreadRawResult, WorkspaceFileResult,
    },
};

use super::widgets::dp;
use super::{
    actions as app_actions,
    browser::BrowserView,
    chrome, code, lightbox,
    markdown::{Links, MarkdownCache, Scroller, Source},
    requests::RequestDock,
    rows,
    terminal::TerminalView,
    timeline::TimelineView,
    widgets,
};
use crate::{
    model::{Model, ModelEvent},
    theme,
};

/// One thing to do with a previewed file: its icon, name and what it does.
type FileAction = (&'static str, SharedString, Rc<dyn Fn(&mut App)>);

/// A drawer title after its icon, as the web draws it.
fn heading(icon: &str, title: impl IntoElement, cx: &App) -> Div {
    let icon = widgets::icon(icon, 16., theme::color(cx, "mutedForeground"));
    headed(icon, title)
}

fn headed(lead: impl IntoElement, title: impl IntoElement) -> Div {
    div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(dp(8.))
        .child(lead)
        .child(div().min_w_0().truncate().child(title))
}

/// The web's centred spinner while a panel loads.
fn loading_block(cx: &App) -> Div {
    div()
        .flex()
        .justify_center()
        .py(dp(40.))
        .child(widgets::spinner().color(theme::color(cx, "mutedForeground")))
}

/// The mark of a linked session still running.
fn running_mark(cx: &App) -> AnyElement {
    widgets::spinner()
        .small()
        .color(theme::color(cx, "infoForeground"))
        .into_any_element()
}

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

enum Loaded<T> {
    Loading,
    Ready(T),
    Failed(String),
}

/// A line of the changes list.
#[derive(Clone, PartialEq)]
enum ChangeRow {
    Git(GitFileChange),
    Edited {
        path: String,
        added: u64,
        removed: u64,
    },
}

impl ChangeRow {
    fn path(&self) -> &str {
        match self {
            Self::Git(file) => &file.path,
            Self::Edited { path, .. } => path,
        }
    }
}

/// The diff of an open file, kept on screen while a newer one is read.
struct ShownDiff {
    /// `Store::git_reads` when it was asked for.
    asked: u64,
    result: Option<Result<GitDiffResult, String>>,
}

struct Changes {
    cwd: String,
    expanded: HashSet<String>,
    diffs: HashMap<String, ShownDiff>,
    rows: Vec<ChangeRow>,
    list: ListState,
    /// Since when the Git status is being read.
    busy: Option<Instant>,
}

impl Default for Changes {
    fn default() -> Self {
        Self {
            cwd: String::new(),
            expanded: HashSet::new(),
            diffs: HashMap::new(),
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            busy: None,
        }
    }
}

/// How long a read takes before the panel says that it is still going on.
const SLOW: Duration = Duration::from_secs(5);

struct Raw {
    thread: String,
    stamp: usize,
    entries: Loaded<Vec<RawEntry>>,
    filter: Option<RawDirection>,
}

struct Preview {
    cwd: String,
    path: String,
    /// The thread whose text named the file.
    thread: Option<String>,
    result: Loaded<WorkspaceFileResult>,
    source: bool,
    /// The file as a picture, decoded once: an image, or an SVG's rendered view.
    picture: Option<Arc<Image>>,
    /// The read-only source view, with the wrap setting it was given.
    editor: Option<(Entity<EditorState>, bool)>,
    /// A line to bring into view once the text it was asked with is here.
    reveal: Option<u32>,
    /// Reads asked for so far, and whether the last one is still out.
    asked: u64,
    pending: bool,
    /// The source view still holds the text of an older read.
    stale: bool,
    /// The properties of a document are open.
    properties: bool,
}

impl Preview {
    /// Where the file turned out to be, as a folder and a path in it.
    fn place(&self) -> (String, String) {
        match &self.result {
            Loaded::Ready(result) if is_absolute_path(&result.resolved_path) => {
                (String::new(), result.resolved_path.clone())
            }
            Loaded::Ready(result) => (self.cwd.clone(), result.resolved_path.clone()),
            _ => (self.cwd.clone(), self.path.clone()),
        }
    }

    /// The text and language of the source view, unless a rendered view shows instead.
    fn source_text(&self) -> Option<(&str, &str)> {
        let Loaded::Ready(result) = &self.result else {
            return None;
        };
        let FilePreviewContent::Text { text, language, .. } = &result.content else {
            return None;
        };
        let rendered = !self.source && (self.markdown() || self.picture.is_some());
        (!rendered).then(|| (text.as_str(), language.as_deref().unwrap_or("plaintext")))
    }

    /// Whether the text can be shown as rendered Markdown, which a part from its middle cannot.
    fn markdown(&self) -> bool {
        matches!(&self.result, Loaded::Ready(WorkspaceFileResult {
            content: FilePreviewContent::Text { language, first_line: None, .. },
            ..
        }) if language.as_deref() == Some("markdown") || self.path.ends_with(".md"))
    }

    /// The first and last line of the file that the text holds.
    fn lines(&self) -> Option<(u32, u32)> {
        let Loaded::Ready(WorkspaceFileResult {
            content: FilePreviewContent::Text {
                text, first_line, ..
            },
            ..
        }) = &self.result
        else {
            return None;
        };
        let first = first_line.unwrap_or(1);
        Some((first, first + (text.lines().count() as u32).max(1) - 1))
    }

    /// Builds the source view once it shows, and keeps its text and wrapping up to date.
    fn sync_editor(&mut self, wrap: bool, window: &mut Window, cx: &mut Context<Drawer>) {
        let Some((text, language)) = self.source_text() else {
            return;
        };
        match &self.editor {
            None => {
                let (text, language) = (text.to_owned(), language.to_owned());
                let editor = cx.new(|cx| {
                    EditorState::new(window, cx)
                        .language(language)
                        .line_number(true)
                        .folding(false)
                        .soft_wrap(wrap)
                        .default_value(text)
                });
                self.editor = Some((editor, wrap));
            }
            Some((editor, wrapped)) => {
                if self.stale {
                    let text = text.to_owned();
                    editor.update(cx, |state, cx| {
                        let place = state.scroll_offset();
                        state.set_value(text, window, cx);
                        state.set_scroll_offset(place, cx);
                    });
                }
                if *wrapped != wrap {
                    editor.update(cx, |state, cx| state.set_soft_wrap(wrap, window, cx));
                }
                let editor = editor.clone();
                self.editor = Some((editor, wrap));
            }
        }
        self.stale = false;
        if let (Some((editor, _)), Some((2.., _))) = (&self.editor, self.lines()) {
            // Drawn without the component that styles the ordinary source view.
            let line = cx.theme().highlight_theme.style.editor_active_line;
            editor.update(cx, |state, _| {
                state.set_editor_style(InputEditorStyle {
                    editor_active_line: line,
                    ..Default::default()
                })
            });
        }
        if !self.pending
            && let Some(line) = self.reveal.take()
            && let Some((first, last)) = self.lines()
            && let Some((editor, _)) = &self.editor
            && (first..=last).contains(&line)
        {
            reveal_line(editor, line - first + 1, window);
        }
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

/// The mark Git's own listing would give a change.
fn status_letter(status: &str, cx: &App) -> Div {
    let (letter, role) = match status {
        "conflicted" => ("!", "errorForeground"),
        "modified" => ("M", "warningForeground"),
        "added" => ("A", "successForeground"),
        "deleted" => ("D", "errorForeground"),
        "renamed" => ("R", "infoForeground"),
        "untracked" => ("U", "successForeground"),
        "submodule" => ("S", "infoForeground"),
        _ => ("?", "mutedForeground"),
    };
    div()
        .w(dp(12.))
        .flex_none()
        .text_center()
        .font_family(rows::mono(cx))
        .text_size(rems(11. / 16.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::color(cx, role))
        .child(letter)
}

/// A path whose folder gives way entirely before the name does.
pub(super) fn path_label(path: &str, old: Option<&str>, cx: &App) -> Div {
    let folder = path.ends_with('/');
    let whole = path.trim_end_matches('/');
    let name = basename(whole);
    let mut directory = whole[..whole.len().saturating_sub(name.len())].to_owned();
    if let Some(old) = old {
        directory.insert_str(0, &format!("{old} → "));
    }
    let (stem, tail) = split_name(name);
    let tail = if folder {
        format!("{tail}/")
    } else {
        tail.to_owned()
    };
    div()
        .min_w_0()
        .flex()
        .overflow_hidden()
        .whitespace_nowrap()
        .font_family(rows::mono(cx))
        .child(
            div()
                .min_w_0()
                .flex_shrink(9999.)
                .truncate()
                .text_color(theme::color(cx, "mutedForeground"))
                .child(directory),
        )
        .child(
            div()
                .min_w_0()
                .flex()
                .child(div().min_w_0().truncate().child(stem.to_owned()))
                .child(div().flex_none().child(tail)),
        )
}

/// What a folder of new files or a submodule holds, by name.
fn inside_list(path: &str, inside: &GitInside, store: &Store, cx: &App) -> AnyElement {
    let files: Rc<[GitFileChange]> = inside.files.clone().into();
    let height = 24. * files.len().min(16) as f32;
    let muted = theme::color(cx, "mutedForeground");
    let shown = files.len();
    let rest = (shown < inside.total as usize).then(|| {
        store.trv(
            "changes.insideMore",
            &[
                ("shown", &shown.to_string()),
                ("n", &inside.total.to_string()),
            ],
        )
    });
    div()
        .py(dp(4.))
        .child(
            uniform_list(
                ElementId::Name(format!("inside:{path}").into()),
                shown,
                move |range, _, cx| {
                    range
                        .map(|at| {
                            let file = &files[at];
                            div()
                                .h(dp(24.))
                                .px(dp(12.))
                                .flex()
                                .items_center()
                                .gap(dp(8.))
                                .text_xs()
                                .child(status_letter(&file.status, cx))
                                .child(
                                    path_label(&file.path, file.old_path.as_deref(), cx).flex_1(),
                                )
                                .child(rows::file_counts(
                                    file.additions.map(u64::from),
                                    file.deletions.map(u64::from),
                                    cx,
                                ))
                        })
                        .collect::<Vec<_>>()
                },
            )
            .h(dp(height)),
        )
        .children(rest.map(|rest| {
            div()
                .px(dp(12.))
                .py(dp(6.))
                .text_xs()
                .text_color(muted)
                .child(rest)
        }))
        .into_any_element()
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

/// The line numbers of a text that starts further down in its file.
struct NumbersFrom {
    first: u32,
    color: Hsla,
}

impl EditorLineNumberRenderer for NumbersFrom {
    fn measure_line_numbers(
        &self,
        digits: usize,
        body: &TextStyle,
        window: &Window,
    ) -> (Pixels, Pixels) {
        let shown = (self.first.to_string().len() + 1).max(digits);
        let size = body.font_size.to_pixels(window.rem_size());
        let font = window.text_system().resolve_font(&body.font());
        let digit = window.text_system().layout_width(font, size, '0');
        (digit * shown, px(12.))
    }

    fn shape_line_number(
        &self,
        number: usize,
        _active: bool,
        body: &TextStyle,
        window: &Window,
        _cx: &App,
    ) -> ShapedLine {
        let label: SharedString = (number + self.first as usize - 1).to_string().into();
        let run = TextRun {
            len: label.len(),
            font: body.font(),
            color: self.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let size = body.font_size.to_pixels(window.rem_size());
        window.text_system().shape_line(label, size, &[run], None)
    }
}

pub struct Drawer {
    model: Entity<Model>,
    changes: Changes,
    raw: Option<Raw>,
    preview: Option<Preview>,
    preview_scroll: ScrollHandle,
    /// `Store::preview_asks` and whether the thread was at rest, when last looked at.
    preview_seen: (u64, bool),
    child: Option<Entity<TimelineView>>,
    /// The linked session's pending requests, which its timeline leaves out.
    child_requests: Option<Entity<RequestDock>>,
    side_input: Option<(String, Entity<TextareaState>, Subscription)>,
    side_scroll: ScrollHandle,
    terminal: Option<Entity<TerminalView>>,
    browser: Option<Entity<BrowserView>>,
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
            preview_scroll: ScrollHandle::new(),
            preview_seen: (0, true),
            child: None,
            child_requests: None,
            side_input: None,
            side_scroll: ScrollHandle::new(),
            terminal: None,
            browser: None,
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
            if !matches!(next, Some(RightDrawer::Terminal { .. })) {
                self.terminal = None;
            }
            if !matches!(next, Some(RightDrawer::Browser { .. })) {
                self.browser = None;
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
                Some(RightDrawer::Changes) => {
                    self.changes = Changes::default();
                }
                Some(RightDrawer::Terminal { cwd }) => {
                    let keep = self
                        .terminal
                        .as_ref()
                        .is_some_and(|term| term.read(cx).cwd() == cwd.as_str());
                    if !keep {
                        let cwd = cwd.clone();
                        self.terminal = Some(cx.new(|cx| TerminalView::new(cwd, window, cx)));
                    }
                }
                Some(RightDrawer::Browser { url }) => {
                    if let Some(browser) = &self.browser {
                        if browser.read(cx).url() != url.as_str() {
                            let url = url.clone();
                            browser.update(cx, |b, cx| b.navigate(url, window, cx));
                        }
                    } else {
                        let url = url.clone();
                        self.browser = Some(cx.new(|cx| BrowserView::new(url, window, cx)));
                    }
                }
                _ => {}
            }
        }
        match &self.drawer {
            Some(RightDrawer::Changes) => self.sync_changes(cx),
            Some(RightDrawer::Raw) => self.sync_raw(cx),
            Some(RightDrawer::Side) => self.sync_side(window, cx),
            Some(RightDrawer::Preview { .. }) => self.sync_preview(cx),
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
        let store = &self.model.read(cx).store;
        let files = store
            .git_status
            .get(&cwd)
            .filter(|status| status.is_repo)
            .map_or(&[][..], |status| &status.files);
        let rows: Vec<ChangeRow> = if files.is_empty() {
            self.thread_id(cx)
                .and_then(|id| store.open.get(&id))
                .map(|thread| edited_files(&thread.items))
                .unwrap_or_default()
                .into_iter()
                .map(|file| ChangeRow::Edited {
                    path: file.path.to_owned(),
                    added: file.added,
                    removed: file.removed,
                })
                .collect()
        } else {
            files.iter().cloned().map(ChangeRow::Git).collect()
        };
        let reading = store.git_status_loading(&cwd);
        if reading && self.changes.busy.is_none() {
            self.changes.busy = Some(Instant::now());
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SLOW).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        } else if !reading {
            self.changes.busy = None;
        }
        let changes = &mut self.changes;
        if rows != changes.rows {
            // Only the changed middle is remeasured, so the scroll position holds.
            let same = |pair: &(&ChangeRow, &ChangeRow)| pair.0.path() == pair.1.path();
            let prefix = changes.rows.iter().zip(&rows).take_while(same).count();
            let suffix = changes.rows[prefix..]
                .iter()
                .rev()
                .zip(rows[prefix..].iter().rev())
                .take_while(same)
                .count();
            let old = changes.rows.len() - suffix;
            changes
                .list
                .splice(prefix..old, rows.len() - suffix - prefix);
            changes.rows = rows;
            let paths: HashSet<&str> = changes.rows.iter().map(ChangeRow::path).collect();
            changes
                .expanded
                .retain(|path| paths.contains(path.as_str()));
            changes
                .diffs
                .retain(|path, _| paths.contains(path.as_str()));
        }
    }

    fn refresh_status(&mut self, cx: &mut Context<Self>) {
        let cwd = self.changes.cwd.clone();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| store.refresh_git_status(&cwd))
        });
    }

    fn toggle_file(&mut self, path: &str, cx: &mut Context<Self>) {
        let changes = &mut self.changes;
        if changes.expanded.remove(path) {
            changes.diffs.remove(path);
        } else {
            changes.expanded.insert(path.to_owned());
        }
        if let Some(row) = changes.rows.iter().position(|row| row.path() == path) {
            changes.list.remeasure_items(row..row + 1);
        }
        cx.notify();
    }

    /// Reads the diff of an open file that is on screen, unless the one shown is as new as the
    /// list it belongs to.
    fn want_diff(&mut self, file: &GitFileChange, cx: &mut Context<Self>) {
        let reads = self.model.read(cx).store.git_reads;
        let shown = self
            .changes
            .diffs
            .entry(file.path.clone())
            .or_insert(ShownDiff {
                asked: u64::MAX,
                result: None,
            });
        if shown.asked == reads {
            return;
        }
        shown.asked = reads;
        let this = cx.weak_entity();
        let file = file.clone();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| this.load_diff(file, reads, cx));
        });
    }

    fn load_diff(&mut self, file: GitFileChange, asked: u64, cx: &mut Context<Self>) {
        let mut params = serde_json::json!({"cwd": self.changes.cwd, "path": file.path});
        if let Some(old) = file.old_path {
            params["oldPath"] = old.into();
        }
        let receiver = self.model.update(cx, |model, cx| {
            model.ask::<GitDiffResult>(cx, "workspace.gitDiff", params)
        });
        let (path, cwd) = (file.path, self.changes.cwd.clone());
        cx.spawn(async move |this, cx| {
            let result = match receiver.await {
                Ok(Ok(diff)) => Ok(diff),
                Ok(Err(error)) => Err(error.message),
                Err(_) => Err("Connection lost".into()),
            };
            let _ = this.update(cx, |this, cx| {
                let current = this.changes.cwd == cwd;
                if let Some(shown) = this.changes.diffs.get_mut(&path)
                    && current
                    && shown.asked == asked
                {
                    shown.result = Some(result);
                    cx.notify();
                }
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

    /// Reads the previewed file. One already shown stays, with its place, until the newer text is
    /// here.
    fn load_preview(
        &mut self,
        cwd: String,
        path: String,
        thread: Option<String>,
        line: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        let kept = self.preview.as_ref().is_some_and(|preview| {
            (&preview.cwd, &preview.path, &preview.thread) == (&cwd, &path, &thread)
                && matches!(preview.result, Loaded::Ready(_))
        });
        if !kept {
            self.preview = Some(Preview {
                cwd: cwd.clone(),
                path: path.clone(),
                thread: thread.clone(),
                result: Loaded::Loading,
                source: false,
                picture: None,
                editor: None,
                reveal: None,
                asked: 0,
                pending: false,
                stale: false,
                properties: false,
            });
        }
        let Some(preview) = &mut self.preview else {
            return;
        };
        preview.asked += 1;
        preview.pending = true;
        let asked = preview.asked;
        super::picture::forget(cx);
        let mut params = serde_json::json!({"cwd": cwd, "path": path, "threadId": thread});
        if let Some(line) = line {
            params["line"] = line.into();
        }
        let receiver = self.model.update(cx, |model, cx| {
            model.ask::<WorkspaceFileResult>(cx, "workspace.readFile", params)
        });
        cx.spawn(async move |this, cx| {
            let result = match receiver.await {
                Ok(Ok(result)) => Loaded::Ready(result),
                Ok(Err(error)) => Loaded::Failed(error.message),
                Err(_) => Loaded::Failed("Connection lost".into()),
            };
            let _ = this.update(cx, |this, cx| {
                let Some(preview) = &mut this.preview else {
                    return;
                };
                if (&preview.cwd, &preview.path, preview.asked) != (&cwd, &path, asked) {
                    return;
                }
                preview.pending = false;
                let same = matches!((&preview.result, &result), (Loaded::Ready(old), Loaded::Ready(new)) if old == new);
                if !same {
                    preview.result = result;
                    preview.picture = None;
                    preview.stale = true;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens what the drawer now points at, and reads it again when a turn has ended.
    fn sync_preview(&mut self, cx: &mut Context<Self>) {
        let Some(RightDrawer::Preview {
            cwd,
            path,
            line,
            thread,
            ..
        }) = self.drawer.clone()
        else {
            return;
        };
        let store = &self.model.read(cx).store;
        let settled = self
            .thread_id(cx)
            .and_then(|id| store.threads.get(&id))
            .is_some_and(|t| matches!(t.status, ThreadStatus::Idle | ThreadStatus::Error));
        let asks = store.preview_asks;
        let (asked, was_settled) = std::mem::replace(&mut self.preview_seen, (asks, settled));
        if asked != asks {
            self.load_preview(cwd, path, thread, line, cx);
            if let Some(preview) = &mut self.preview {
                preview.reveal = line;
                preview.source |= line.is_some();
            }
        } else if settled && !was_settled {
            self.load_preview(cwd, path, thread, line, cx);
        }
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

    /// The room a header has for its title and buttons, which the web's narrow-drawer rules
    /// measure. A drawer over the page is as wide as the window allows.
    fn header_room(&self, controls: f32, cx: &App) -> f32 {
        let model = self.model.read(cx);
        if model.drawer_covers {
            return f32::MAX;
        }
        model.store.ui.drawer_width as f32 - controls - 24.
    }

    fn frame(
        &self,
        title: AnyElement,
        actions: Vec<AnyElement>,
        controls: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let close = self.model.read(cx).store.tr("drawer.collapse");
        let model = self.model.clone();
        // As on the web: changes and preview pack their buttons close, a linked session starts
        // nearer the edge for its back button, and the raw log's filter row carries the
        // divider instead of its header.
        let (gap, start, divided) = match self.drawer {
            Some(RightDrawer::Changes | RightDrawer::Preview { .. }) => (2., 16., true),
            Some(RightDrawer::Child { .. }) => (8., 8., true),
            Some(RightDrawer::Raw) => (8., 16., false),
            _ => (8., 16., true),
        };
        let border = theme::color(cx, "border");
        let buttons = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(dp(gap))
            .occlude()
            .children(actions)
            .child(
                widgets::icon_button("close-drawer", "panel-right-close", close, cx).on_click(
                    move |_, _, cx| {
                        model.update(cx, |model, cx| model.act(cx, |store| store.close_drawer()));
                    },
                ),
            );
        div().size_full().flex().flex_col().child(
            chrome::drag_region(
                div()
                    .h(dp(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(dp(8.))
                    .pl(dp(start))
                    .pr(dp(8. + controls))
                    .when(divided, |d| d.border_b_1().border_color(border)),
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
        let status = store.git_status.get(&cwd);
        let repo = status.filter(|s| s.is_repo);
        let error = store.git_status_errors.get(&cwd).cloned();
        let loading = store.git_status_loading(&cwd);
        let refresh = store.tr("changes.refresh");
        let muted = theme::color(cx, "mutedForeground");
        let rows = &self.changes.rows;
        let mut actions = Vec::new();
        if rows.len() >= 2 {
            let all_open = rows
                .iter()
                .all(|row| self.changes.expanded.contains(row.path()));
            let (icon, label) = if all_open {
                ("chevrons-down-up", store.tr("changes.collapseAll"))
            } else {
                ("chevrons-up-down", store.tr("changes.expandAll"))
            };
            actions.push(
                widgets::icon_button("expand-changes", icon, label, cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let changes = &mut this.changes;
                        changes.expanded.clear();
                        if !all_open {
                            let paths = changes.rows.iter().map(|row| row.path().to_owned());
                            changes.expanded.extend(paths);
                        }
                        changes
                            .diffs
                            .retain(|path, _| changes.expanded.contains(path));
                        changes.list.remeasure();
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        actions.push(
            widgets::icon_button("refresh-changes", "refresh-cw", refresh, cx)
                .loading(loading)
                .disabled(cwd.is_empty())
                .on_click(cx.listener(|this, _, _, cx| this.refresh_status(cx)))
                .into_any_element(),
        );
        let room = self.header_room(controls, cx);
        let branch = status
            .and_then(|s| s.branch.clone())
            .filter(|_| room >= 256.);
        let title = heading("file-diff", store.tr("changes.title").to_owned(), cx)
            .when_some(branch, |d, b| {
                d.child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(dp(4.))
                        .text_xs()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(muted)
                        .child(widgets::icon("git-branch", 12., muted))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(rows::mono(cx))
                                .child(b),
                        ),
                )
            })
            .into_any_element();
        let label = |text: String| {
            div()
                .flex_none()
                .px(dp(16.))
                .pt(dp(12.))
                .pb(dp(6.))
                .text_xs()
                .text_color(muted)
                .child(text)
        };
        let blank = |text: &str| {
            div()
                .px(dp(16.))
                .py(dp(32.))
                .text_center()
                .text_sm()
                .text_color(muted)
                .child(text.to_owned())
                .into_any_element()
        };
        let slow = self
            .changes
            .busy
            .is_some_and(|since| loading && since.elapsed() >= SLOW);
        let listed_edits = matches!(rows.first(), Some(ChangeRow::Edited { .. }));
        let body = if cwd.is_empty() {
            blank(store.tr("changes.noFolder"))
        } else if status.is_none() && error.is_none() {
            loading_block(cx).into_any_element()
        } else if rows.is_empty() {
            if error.is_some() {
                div().into_any_element()
            } else if repo.is_some() {
                blank(store.tr("changes.clean"))
            } else {
                blank(store.tr("changes.notRepoEmpty"))
            }
        } else {
            let heading = if listed_edits {
                let clean = repo.is_some() && error.is_none();
                store
                    .tr(if clean {
                        "changes.cleanEdited"
                    } else {
                        "changes.notRepo"
                    })
                    .to_owned()
            } else {
                let count = |f: fn(&GitStatusResult) -> u32| repo.map_or(0, f).to_string();
                let (shown, all) = (count(listed_count), count(changed_count));
                if shown == all {
                    store.trv("changes.workingTree", &[("n", &all)])
                } else {
                    store.trv("changes.showing", &[("shown", &shown), ("n", &all)])
                }
            };
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(label(heading))
                .child(div().flex_1().min_h_0().px(dp(8.)).child(
                    list(self.changes.list.clone(), cx.processor(Self::change_row)).size_full(),
                ))
                .into_any_element()
        };
        let failed = error.map(|error| {
            let model = &self.model.read(cx).store;
            div()
                .flex_none()
                .flex()
                .items_start()
                .gap(dp(8.))
                .px(dp(16.))
                .pt(dp(12.))
                .text_xs()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_color(theme::color(cx, "errorForeground"))
                                .child(model.tr("changes.failed")),
                        )
                        .child(div().text_color(muted).child(error)),
                )
                .child(
                    Button::new("retry-changes")
                        .outline()
                        .xsmall()
                        .icon(widgets::lucide("refresh-cw"))
                        .label(model.tr("common.retry"))
                        .disabled(loading)
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_status(cx))),
                )
        });
        let slow = slow.then(|| label(self.model.read(cx).store.tr("changes.slow").to_owned()));
        self.frame(title, actions, controls, cx)
            .children(slow)
            .children(failed)
            .child(body)
            .into_any_element()
    }

    fn change_row(
        &mut self,
        index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(row) = self.changes.rows.get(index).cloned() else {
            return div().into_any_element();
        };
        let open = self.changes.expanded.contains(row.path());
        let body = open.then(|| match &row {
            ChangeRow::Git(file) => {
                self.want_diff(file, cx);
                self.git_diff(file, cx)
            }
            ChangeRow::Edited { path, .. } => self.edits(path, cx),
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .when(index + 1 == self.changes.rows.len(), |d| d.pb(dp(8.)))
            .child(self.file_row(&row, open, cx))
            .children(body.map(|body| {
                div()
                    .mx(dp(8.))
                    .mt(dp(2.))
                    .mb(dp(8.))
                    .min_w_0()
                    .rounded(dp(10.))
                    .border_1()
                    .border_color(theme::color(cx, "border"))
                    .bg(theme::color(cx, "codeBackground"))
                    .overflow_hidden()
                    .child(body)
            }))
            .into_any_element()
    }

    fn file_row(&self, row: &ChangeRow, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let mention = store.tr("changes.mentionFile");
        let copy = store.tr("open.copyFilePath");
        let resumable = self
            .thread_id(cx)
            .and_then(|id| store.threads.get(&id).map(|t| t.resumable))
            .unwrap_or(false);
        let muted = theme::color(cx, "mutedForeground");
        let cwd = self.changes.cwd.clone();
        let path = row.path();
        let (file, added, removed) = match row {
            ChangeRow::Git(file) => (
                Some(file),
                file.additions.map(u64::from),
                file.deletions.map(u64::from),
            ),
            ChangeRow::Edited { added, removed, .. } => (None, Some(*added), Some(*removed)),
        };
        let root = file.and_then(|_| store.git_status.get(&cwd)?.root.as_deref());
        let full = root.map_or_else(
            || path.to_owned(),
            |root| Path::new(root).join(path).to_string_lossy().into_owned(),
        );
        let old = file.and_then(|file| file.old_path.as_deref());
        let count = file
            .and_then(|file| file.files)
            .map(|files| store.trv("changes.folderFiles", &[("n", &files.to_string())]));
        let group = SharedString::from(format!("change:{path}"));
        let toggle = path.to_owned();
        let thread = self.thread_id(cx);
        let (mention_model, mention_path) = (self.model.clone(), relative_to_cwd(&full, &cwd));
        let (copy_model, copy_path) = (self.model.clone(), full.clone());
        let local = store.host.is_none() && !cwd.is_empty();
        let links = Links::new(&self.model, Some(cwd.clone()));
        let open_button = local.then(|| {
            let id = SharedString::from(format!("open:{path}"));
            code::open_file_button(id, &links, full.clone(), cx)
        });
        // A deleted file is not there to be opened.
        let menu = file
            .is_none_or(|file| file.status != "deleted")
            .then(|| (links.clone(), full.clone()));
        let hint = SharedString::from(match old {
            Some(old) => format!("{old} → {path}"),
            None => full,
        });
        let row = div()
            .id(ElementId::Name(format!("file:{path}").into()))
            .group(group.clone())
            .h(dp(32.))
            .flex()
            .items_center()
            .gap(dp(8.))
            .px(dp(8.))
            .rounded(dp(6.))
            .text_xs()
            .hover(|s| s.bg(theme::color(cx, "accent")))
            .cursor_pointer()
            .child(widgets::icon(
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                14.,
                muted,
            ))
            .children(file.map(|file| status_letter(&file.status, cx)))
            .child(path_label(path, old, cx).flex_1())
            .children(count.map(|count| div().flex_none().text_color(muted).child(count)))
            .child(rows::file_counts(added, removed, cx))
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
                    .children(open_button),
            )
            .when_some(menu, |d, (links, path)| {
                d.on_mouse_down(MouseButton::Right, move |event, _, cx| {
                    links.file_menu(event.position, &path, cx)
                })
            })
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_file(&toggle, cx)));
        widgets::with_tooltip(row, hint).into_any_element()
    }

    /// The diff of one Git change, as last read.
    fn git_diff(&self, file: &GitFileChange, cx: &mut Context<Self>) -> AnyElement {
        let muted = theme::color(cx, "mutedForeground");
        let line = || div().px(dp(12.)).py(dp(6.)).text_xs().text_color(muted);
        let diff = match self
            .changes
            .diffs
            .get(&file.path)
            .and_then(|shown| shown.result.as_ref())
        {
            Some(Ok(diff)) => diff,
            Some(Err(error)) => {
                return line()
                    .text_color(theme::color(cx, "errorForeground"))
                    .child(error.clone())
                    .into_any_element();
            }
            None => {
                return div()
                    .flex()
                    .justify_center()
                    .py(dp(12.))
                    .child(widgets::spinner().small().color(muted))
                    .into_any_element();
            }
        };
        let store = &self.model.read(cx).store;
        let mut notes: Vec<String> = Vec::new();
        if let Some(name) = &diff.filter {
            notes.push(store.trv("changes.filter", &[("name", name)]));
        }
        if let Some((from, to)) = &diff.mode {
            notes.push(store.trv("changes.mode", &[("from", from), ("to", to)]));
        }
        if let Some(name) = &diff.encoding {
            notes.push(store.trv("changes.encoding", &[("name", name)]));
        }
        if let Some((from, to)) = &diff.commits {
            let short = |commit: &Option<String>| {
                commit
                    .as_deref()
                    .map_or("—".to_owned(), |commit| commit.chars().take(10).collect())
            };
            notes.push(store.trv(
                "changes.submoduleCommit",
                &[("from", &short(from)), ("to", &short(to))],
            ));
        }
        let inside = diff
            .inside
            .as_ref()
            .filter(|inside| !inside.files.is_empty());
        if file.status == "submodule" && inside.is_some() {
            notes.push(store.tr("changes.submoduleDirty").into());
        }
        if diff.binary {
            notes.push(store.tr("changes.binary").into());
        }
        let text = !diff.binary
            && diff.filter.is_none()
            && diff.commits.is_none()
            && diff.inside.is_none()
            && (diff.mode.is_none() || diff.diff.is_some());
        let truncated = (diff.truncated && !diff.binary).then(|| store.tr("changes.truncated"));
        div()
            .children(notes.into_iter().map(|note| line().child(note)))
            .children(inside.map(|inside| inside_list(&file.path, inside, store, cx)))
            .when(text, |d| {
                let content = ToolContent::Diff {
                    path: diff.path.clone(),
                    old_text: diff.old_text.clone(),
                    new_text: diff.new_text.clone(),
                    unified: diff.diff.clone(),
                };
                d.child(code::diff_block(
                    &format!("git:{}", file.path),
                    &content,
                    &Links::new(&self.model, None),
                    true,
                    None,
                    &|_| Vec::new(),
                    cx,
                ))
            })
            .children(truncated.map(|note| line().child(note)))
            .into_any_element()
    }

    /// This thread's own edits of one file.
    fn edits(&self, path: &str, cx: &mut Context<Self>) -> AnyElement {
        let Some(id) = self.thread_id(cx) else {
            return div().into_any_element();
        };
        let store = &self.model.read(cx).store;
        let files = store
            .open
            .get(&id)
            .map(|thread| edited_files(&thread.items))
            .unwrap_or_default();
        let Some(file) = files.into_iter().find(|file| file.path == path) else {
            return div().into_any_element();
        };
        let muted = theme::color(cx, "mutedForeground");
        let border = theme::color(cx, "border");
        let blocks = file.blocks.iter().enumerate().map(|(index, block)| {
            div()
                .when(index > 0, |d| d.border_t_1().border_color(border))
                .child(code::diff_block(
                    &format!("edited:{path}:{index}"),
                    block,
                    &Links::new(&self.model, None),
                    true,
                    None,
                    &|_| Vec::new(),
                    cx,
                ))
        });
        let mut waiting = false;
        let mut failed = None;
        let mut wanted = Vec::new();
        for item in &file.omitted {
            match store.tool_body_error(&id, item) {
                Some(error) => failed = Some((error.to_owned(), (*item).to_owned())),
                None => {
                    waiting = true;
                    if !store.loading_tool_body(&id, item) {
                        wanted.push((*item).to_owned());
                    }
                }
            }
        }
        let thread = id.clone();
        let failed = failed.map(|(error, item)| {
            let model = self.model.clone();
            div()
                .flex()
                .items_center()
                .gap(dp(8.))
                .px(dp(12.))
                .py(dp(6.))
                .text_xs()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(theme::color(cx, "errorForeground"))
                        .child(error),
                )
                .child(
                    Button::new("retry-edits")
                        .outline()
                        .xsmall()
                        .label(store.tr("common.retry"))
                        .on_click(move |_, _, cx| {
                            model.update(cx, |model, cx| {
                                model.act(cx, |store| store.retry_tool_body(&id, &item))
                            });
                        }),
                )
        });
        let edits = div()
            .children(blocks)
            .children(failed)
            .when(waiting, |d| {
                d.child(
                    div()
                        .flex()
                        .justify_center()
                        .py(dp(8.))
                        .child(widgets::spinner().small().color(muted)),
                )
            })
            .into_any_element();
        if !wanted.is_empty() {
            let (model, id) = (self.model.clone(), thread);
            cx.defer(move |cx| {
                model.update(cx, |model, cx| {
                    model.act(cx, |store| store.load_tool_bodies(&id, &wanted))
                });
            });
        }
        edits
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
                    (_, status) if thread_state::is_busy(status) => Some(running_mark(cx)),
                    (Some((ToolStatus::InProgress | ToolStatus::Pending, _)), _) => {
                        Some(running_mark(cx))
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
                            .child(child.label().to_owned()),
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
        let empty_row = rows.is_empty().then(|| {
            div()
                .px(dp(8.))
                .py(dp(24.))
                .text_center()
                .text_sm()
                .text_color(muted)
                .child(empty)
        });
        let title = heading("corner-down-right", title, cx);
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
        // The web drops the words beside the icon when the header is under 17rem.
        let labelled = self.header_room(controls, cx) >= 272.;
        let back = match from_parent {
            Some(parent) => {
                let (model, parent) = (self.model.clone(), parent.to_owned());
                div().flex_none().occlude().child(
                    widgets::icon_button("back-children", "arrow-left", back, cx).on_click(
                        move |_, _, cx| {
                            let parent = parent.clone();
                            model.update(cx, |model, cx| {
                                model.act(cx, |store| {
                                    store.open_drawer(RightDrawer::Children { parent })
                                })
                            });
                        },
                    ),
                )
            }
            None => div().flex_none().w(dp(8.)),
        };
        let title = div()
            .flex()
            .items_center()
            .gap(dp(8.))
            .child(back)
            .when_some(summary.as_ref(), |d, s| {
                d.child(widgets::agent_icon(&s.agent_id, 16., cx))
            })
            .child(
                div().min_w_0().flex_1().truncate().child(
                    summary
                        .as_ref()
                        .map_or_else(|| fallback.to_owned(), |s| s.label().to_owned()),
                ),
            )
            .when(
                summary
                    .as_ref()
                    .is_some_and(|s| thread_state::is_busy(s.status)),
                |d| d.child(running_mark(cx)),
            )
            .into_any_element();
        let (model, id) = (self.model.clone(), thread.to_owned());
        let actions = vec![
            Button::new("open-full")
                .ghost()
                .xsmall()
                .h(dp(24.))
                .text_color(theme::color(cx, "mutedForeground"))
                .icon(widgets::lucide("external-link"))
                .map(|b| {
                    if labelled {
                        b.label(full)
                    } else {
                        b.tooltip(full)
                    }
                })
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
        ];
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
        let links = Links::new(&self.model, None);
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
                .child(super::markdown::view(
                    &parsed,
                    &links,
                    super::markdown::SMALL,
                    cx,
                ));
        }
        for question in &questions {
            body = body.child(bubble(question.question.clone()));
            body = body.child(match &question.error {
                Some(error) => div()
                    .text_color(theme::color(cx, "errorForeground"))
                    .child(error.clone())
                    .into_any_element(),
                None => widgets::spinner().small().color(muted).into_any_element(),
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
                widgets::icon_button("clear-side", "trash-2", clear, cx)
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
        // Each direction's badge: its tint, how strong, and its text.
        let directions = [
            (
                RawDirection::Spawn,
                store.tr("raw.dir.spawn"),
                ("foreground", 0.08, "foreground"),
            ),
            (
                RawDirection::Sent,
                store.tr("raw.dir.sent"),
                ("info", 0.1, "infoForeground"),
            ),
            (
                RawDirection::Received,
                store.tr("raw.dir.received"),
                ("success", 0.1, "successForeground"),
            ),
            (
                RawDirection::Stderr,
                store.tr("raw.dir.stderr"),
                ("warning", 0.1, "warningForeground"),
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
        let border = theme::color(cx, "border");
        let export: Vec<String> = filtered
            .iter()
            .filter_map(|e| serde_json::to_string(e).ok())
            .collect();
        let (copy_model, export) = (self.model.clone(), export.join("\n"));
        // The web drops the copy button's words when the header is under 17rem.
        let labelled = self.header_room(controls, cx) >= 272.;
        let actions = vec![
            widgets::icon_button("raw-refresh", "refresh-cw", refresh, cx)
                .on_click(cx.listener(|this, _, _, cx| this.load_raw(cx)))
                .into_any_element(),
            Button::new("raw-copy")
                .outline()
                .xsmall()
                .h(dp(24.))
                .icon(widgets::lucide("copy"))
                .map(|b| {
                    if labelled {
                        b.label(copy_all)
                    } else {
                        b.tooltip(copy_all)
                    }
                })
                .disabled(filtered.is_empty())
                .on_click(move |_, _, cx| app_actions::copy(&copy_model, &export, cx))
                .into_any_element(),
        ];
        let mut chips = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(dp(4.))
            .px(dp(12.))
            .pb(dp(8.))
            .border_b_1()
            .border_color(border);
        for (value, label) in
            std::iter::once((None, all)).chain(directions.iter().map(|(d, l, _)| (Some(*d), *l)))
        {
            let selected = filter == value;
            chips = chips.child(
                Button::new(SharedString::from(format!("raw-filter:{label}")))
                    .ghost()
                    .xsmall()
                    .h(dp(24.))
                    .px(dp(8.))
                    .font_weight(FontWeight::MEDIUM)
                    .selected(selected)
                    .when(!selected, |b| b.text_color(muted))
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
                let (_, label, (tint, share, text)) = directions
                    .iter()
                    .find(|(d, _, _)| *d == entry.direction)
                    .copied()
                    .unwrap_or((RawDirection::Sent, "", ("info", 0.1, "infoForeground")));
                let time = chrono::DateTime::from_timestamp_millis(entry.ts)
                    .map(|d| {
                        d.with_timezone(&chrono::Local)
                            .format("%H:%M:%S%.3f")
                            .to_string()
                    })
                    .unwrap_or_default();
                let (model, line) = (self.model.clone(), entry.text.clone());
                let group = SharedString::from(format!("raw-row:{index}"));
                let badge = div()
                    .rounded(dp(4.))
                    .px(dp(4.))
                    .py(dp(1.))
                    .text_size(rems(10. / 16.))
                    .line_height(rems(14. / 16.))
                    .font_weight(FontWeight::MEDIUM)
                    .bg(theme::color(cx, tint).opacity(share))
                    .text_color(theme::color(cx, text))
                    .child(label.to_uppercase());
                div()
                    .group(group.clone())
                    .flex()
                    .gap(dp(8.))
                    .px(dp(12.))
                    .py(dp(6.))
                    .border_b_1()
                    .border_color(border.opacity(0.6))
                    .hover(|s| s.bg(theme::color(cx, "accent").opacity(0.5)))
                    .text_size(rems(11.5 / 16.))
                    .line_height(relative(1.625))
                    .font_family(rows::mono(cx))
                    .child(
                        div()
                            .w(dp(92.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .items_start()
                            .gap(dp(4.))
                            .child(div().text_color(muted).child(time))
                            .child(badge),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(theme::color(cx, "foreground").opacity(0.9))
                            .child(gpui_kit::base::SelectableText::new(
                                ("raw-line", index),
                                entry.text.clone(),
                            )),
                    )
                    .child(
                        div()
                            .flex_none()
                            .invisible()
                            .group_hover(group, |s| s.visible())
                            .child(
                                widgets::icon_button_xs(
                                    ("raw-copy-line", index),
                                    "copy",
                                    copy_line,
                                    cx,
                                )
                                .size(dp(20.))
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
            .when(loading, |d| d.child(loading_block(cx)))
            .when_some(error, |d, e| {
                d.child(
                    div()
                        .px(dp(16.))
                        .py(dp(8.))
                        .text_sm()
                        .text_color(theme::color(cx, "errorForeground"))
                        .child(e),
                )
            })
            .when(!loading && lines.is_empty(), |d| {
                d.child(
                    div()
                        .px(dp(16.))
                        .py(dp(40.))
                        .text_center()
                        .text_sm()
                        .text_color(muted)
                        .child(empty),
                )
            })
            .when(truncated, |d| {
                d.child(
                    div()
                        .px(dp(16.))
                        .py(dp(8.))
                        .border_b_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(muted)
                        .child(dropped),
                )
            })
            .children(lines);
        let title = div()
            .flex()
            .flex_col()
            .child(div().line_height(rems(1.25)).truncate().child(title))
            .child(
                div()
                    .whitespace_normal()
                    .line_clamp(2)
                    .text_ellipsis()
                    .text_xs()
                    .line_height(rems(1.))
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

    /// Scrolls the previewed document until `line` is near the top.
    pub fn show_line(&mut self, line: Bounds<Pixels>, cx: &mut Context<Self>) {
        let mut offset = self.preview_scroll.offset();
        offset.y -= line.top() - self.preview_scroll.bounds().top() - px(16.);
        offset.y = offset.y.clamp(-self.preview_scroll.max_offset().y, px(0.));
        self.preview_scroll.set_offset(offset);
        cx.notify();
    }

    /// The properties at the start of a document, one line until opened.
    fn properties(&self, properties: String, cx: &mut Context<Self>) -> AnyElement {
        let open = self.preview.as_ref().is_some_and(|p| p.properties);
        let muted = theme::color(cx, "mutedForeground");
        let line = properties
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let toggle = {
            let this = cx.weak_entity();
            move |cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(preview) = &mut this.preview {
                        preview.properties = !preview.properties;
                        cx.notify();
                    }
                });
            }
        };
        let clicked = toggle.clone();
        div()
            .pb(dp(12.))
            .text_xs()
            .text_color(muted)
            .child(
                widgets::disclosure(div().id("document-properties"), open, toggle)
                    .aria_label(line.clone())
                    .flex()
                    .items_center()
                    .gap(dp(4.))
                    .cursor_pointer()
                    .child(widgets::icon(
                        if open {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        12.,
                        muted,
                    ))
                    .child(div().flex_1().min_w_0().truncate().child(line))
                    .on_click(move |_, _, cx| clicked(cx)),
            )
            .when(open, |d| {
                d.child(
                    div()
                        .mt(dp(6.))
                        .px(dp(12.))
                        .py(dp(8.))
                        .rounded(dp(6.))
                        .bg(theme::color(cx, "muted"))
                        .font_family(rows::mono(cx))
                        .whitespace_normal()
                        .child(properties),
                )
            })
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
            preview.sync_editor(wrap, window, cx);
        }
        let Some(preview) = &self.preview else {
            return div().into_any_element();
        };
        let picture = preview.picture.clone();
        let store = &self.model.read(cx).store;
        let more = store.tr("thread.more");
        let lines = preview.lines();
        let truncated_note = lines.map(|(from, to)| {
            let outside = line.filter(|line| !(from..=to).contains(line));
            let note = store.trv(
                "preview.part",
                &[("from", &from.to_string()), ("to", &to.to_string())],
            );
            (
                outside.map(|line| store.trv("preview.lineOutside", &[("n", &line.to_string())])),
                note,
            )
        });
        let problem = |problem: Option<PreviewProblem>| {
            problem.map(|problem| {
                store.tr(match problem {
                    PreviewProblem::Binary => "preview.binary",
                    PreviewProblem::Encoding => "preview.encoding",
                    PreviewProblem::ImageTooLarge => "preview.imageTooLarge",
                    PreviewProblem::PdfTooLarge => "preview.pdfTooLarge",
                })
            })
        };
        let failed = store.tr("preview.loadFailed");
        let retry = store.tr("common.retry");
        let source_label = store.tr("preview.rendered");
        let muted = theme::color(cx, "mutedForeground");
        let (cwd, path) = preview.place();
        let name = basename(&path).to_owned();
        let source = preview.source;
        let mut size = None;
        let file = FileTarget {
            path: path.clone(),
            line,
        };
        let links = Links {
            thread: preview.thread.clone(),
            ..Links::new(&self.model, Some(cwd.clone()).filter(|cwd| !cwd.is_empty()))
        };
        let offered = links.offered(&file, cx);
        let button = |id: &'static str, with: OpenWith| {
            let (_, label) = offered.iter().find(|(choice, _)| *choice == with)?;
            let (links, file) = (links.clone(), file.clone());
            Some(
                Button::new(id)
                    .outline()
                    .small()
                    .icon(widgets::lucide(with.icon()))
                    .label(*label)
                    .on_click(move |_, _, cx| links.open_with(&file, with, cx)),
            )
        };
        let page = verre_proto::files::is_page(&path);
        // Markdown and SVG have a rendered view beside their source.
        let mut rendered_view = false;
        // The source view scrolls by itself, in the room the drawer leaves it.
        let source_view = preview
            .source_text()
            .and(preview.editor.as_ref())
            .map(|(editor, _)| editor.clone());
        let fills = source_view.is_some();
        let body = match &preview.result {
            Loaded::Loading => loading_block(cx).into_any_element(),
            Loaded::Failed(error) => {
                let (cwd, path) = (cwd.clone(), path.clone());
                let thread = preview.thread.clone();
                div()
                    .px(dp(24.))
                    .py(dp(40.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(dp(12.))
                    .text_center()
                    .child(div().text_sm().text_color(muted).child(failed))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::color(cx, "errorForeground"))
                            .child(error.clone()),
                    )
                    .child(
                        Button::new("retry")
                            .outline()
                            .small()
                            .icon(widgets::lucide("refresh-cw"))
                            .label(retry)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.load_preview(
                                    cwd.clone(),
                                    path.clone(),
                                    thread.clone(),
                                    line,
                                    cx,
                                )
                            })),
                    )
                    .into_any_element()
            }
            Loaded::Ready(result) => {
                size = Some(match &result.content {
                    FilePreviewContent::Text {
                        encoding: Some(encoding),
                        ..
                    } => format!("{} · {encoding}", bytes(result.size_bytes)),
                    _ => bytes(result.size_bytes),
                });
                match result.content.clone() {
                    FilePreviewContent::Text {
                        text,
                        truncated,
                        first_line,
                        ..
                    } => {
                        let is_markdown = preview.markdown();
                        let is_svg = !truncated && picture.is_some();
                        rendered_view = is_markdown || is_svg;
                        let mut column = div().flex().flex_col().p(dp(12.));
                        if let Some(open) = button("open-page", OpenWith::Default).filter(|_| page)
                        {
                            column = column.child(div().flex_none().flex().pb(dp(10.)).child(open));
                        }
                        if let Some((outside, part)) = truncated_note {
                            let note: Vec<String> = outside
                                .into_iter()
                                .chain(truncated.then_some(part))
                                .collect();
                            if !note.is_empty() {
                                column = column.child(
                                    div()
                                        .flex_none()
                                        .pb(dp(6.))
                                        .text_xs()
                                        .text_color(muted)
                                        .child(note.join(" ")),
                                );
                            }
                        }
                        if let Some(editor) = &source_view {
                            column =
                                column
                                    .size_full()
                                    .child(div().flex_1().min_h_0().text_xs().map(|d| {
                                        match first_line {
                                            Some(first) => d.font_family(rows::mono(cx)).child(
                                                gpui_kit::base::input::Editor::new(editor)
                                                    .with_line_number_renderer(NumbersFrom {
                                                        first,
                                                        color: muted,
                                                    }),
                                            ),
                                            None => d.child(
                                                Editor::new(editor)
                                                    .readonly(true)
                                                    .appearance(false)
                                                    .bordered(false)
                                                    .h(relative(1.)),
                                            ),
                                        }
                                    }));
                        } else if let Some(picture) = picture.clone().filter(|_| !source) {
                            column = column.child(self.preview_picture(picture, &name));
                        } else {
                            let links = Links {
                                document: Some(path.clone()),
                                scroller: Some(Scroller::Drawer(cx.weak_entity())),
                                thread: None,
                                ..links.clone()
                            };
                            let kind = Source {
                                agent: false,
                                files: Files::Document,
                            };
                            let (properties, text) = match outline::front_matter(&text) {
                                Some((properties, text)) => (properties.to_owned(), text),
                                None => (String::new(), text.as_str()),
                            };
                            let parsed =
                                self.markdown
                                    .parsed(&format!("preview:{path}"), text, kind, cx);
                            column = column
                                .px(dp(20.))
                                .py(dp(16.))
                                .text_sm()
                                .when(!properties.trim().is_empty(), |d| {
                                    d.child(self.properties(properties, cx))
                                })
                                .child(super::markdown::view(
                                    &parsed,
                                    &links,
                                    super::markdown::SMALL,
                                    cx,
                                ));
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
                    FilePreviewContent::Unsupported {
                        reason,
                        problem: kind,
                    } => div()
                        .p(dp(16.))
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(dp(12.))
                        .text_sm()
                        .text_color(muted)
                        .child(problem(kind).map_or(reason, str::to_owned))
                        .children(button("open-unshown", OpenWith::Default))
                        .into_any_element(),
                    FilePreviewContent::Directory {} => {
                        let (links, file, model) =
                            (links.clone(), file.clone(), self.model.clone());
                        cx.defer(move |cx| {
                            links.open_with(&file, OpenWith::Reveal, cx);
                            model.update(cx, |model, cx| {
                                model.act(cx, |store| store.close_drawer())
                            });
                        });
                        div().into_any_element()
                    }
                    FilePreviewContent::Pdf {} => div()
                        .p(dp(16.))
                        .children(button("open-pdf", OpenWith::Default))
                        .into_any_element(),
                }
            }
        };
        let room = self.header_room(controls, cx);
        let back = match &self.drawer {
            Some(RightDrawer::Preview {
                from: Some(from), ..
            }) => match from.as_ref() {
                RightDrawer::Preview { path, .. } => path.rsplit(['/', '\\']).next(),
                _ => None,
            },
            _ => None,
        };
        let back = back.map(|name| {
            let store = &self.model.read(cx).store;
            store.trv("preview.back", &[("name", name)])
        });
        let mut actions = Vec::new();
        if rendered_view {
            actions.push(
                widgets::icon_button("toggle-source", "eye", source_label, cx)
                    .selected(!source)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(preview) = &mut this.preview {
                            preview.source = !preview.source;
                            cx.notify();
                        }
                    }))
                    .into_any_element(),
            );
        }
        let files: Vec<FileAction> = offered
            .iter()
            .filter(|(with, _)| *with != OpenWith::Preview)
            .map(|(with, label)| {
                let (links, file, with) = (links.clone(), file.clone(), *with);
                let run = move |cx: &mut App| links.open_with(&file, with, cx);
                let action: Rc<dyn Fn(&mut App)> = Rc::new(run);
                (with.icon(), SharedString::from(*label), action)
            })
            .collect();
        // In a narrow drawer the file actions fold into one menu, as on the web.
        if room < 256. {
            actions.push(
                widgets::invocable(widgets::icon_button("preview-more", "ellipsis", more, cx))
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                        files.iter().fold(menu, |menu, (icon, label, run)| {
                            let run = run.clone();
                            menu.item(
                                PopupMenuItem::new(label.clone())
                                    .icon(widgets::lucide(icon))
                                    .on_click(move |_, _, cx| run(cx)),
                            )
                        })
                    })
                    .into_any_element(),
            );
        } else {
            for (icon, label, run) in files {
                actions.push(
                    widgets::icon_button(icon, icon, label, cx)
                        .on_click(move |_, _, cx| run(cx))
                        .into_any_element(),
                );
            }
        }
        let title = match back {
            Some(label) => {
                let model = self.model.clone();
                let button = widgets::icon_button("preview-back", "arrow-left", label, cx)
                    .on_click(move |_, _, cx| {
                        model.update(cx, |model, cx| model.act(cx, |store| store.preview_back()))
                    });
                // As far left as the file's icon it takes the place of.
                headed(div().ml(dp(-6.)).occlude().child(button), name)
            }
            None => heading("file", name, cx),
        };
        // Which of the files of this name it is.
        let folder = path.rfind(['/', '\\']).map(|end| &path[..end]);
        let folder = folder.filter(|folder| !folder.is_empty() && room >= 320.);
        let home = self.model.read(cx).store.app.as_ref();
        let home = home.map_or("", |app| app.home_dir.as_str());
        let folder = folder.map(|folder| match within(folder, home) {
            Some(rest) => format!("~/{rest}"),
            None => folder.to_owned(),
        });
        let title = title
            .when_some(folder, |d, folder| {
                d.child(widgets::with_tooltip(
                    div()
                        .id("preview-folder")
                        .min_w(dp(48.))
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis_start()
                        .text_xs()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(muted)
                        .child(folder),
                    path.clone(),
                ))
            })
            .when_some(size.filter(|_| room >= 320.), |d, size| {
                d.child(
                    div()
                        .flex_none()
                        .rounded(dp(6.))
                        .bg(theme::color(cx, "muted"))
                        .px(dp(6.))
                        .py(dp(2.))
                        .text_size(rems(11. / 16.))
                        .line_height(rems(1.))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(muted)
                        .child(size),
                )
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
                    .track_scroll(&self.preview_scroll)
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
            Some(RightDrawer::Terminal { cwd }) => self.terminal_view(&cwd, controls, cx),
            Some(RightDrawer::Browser { .. }) => self.browser_view(controls, cx),
            None => div().into_any_element(),
        }
    }

    fn browser_view(&mut self, controls: f32, cx: &mut Context<Self>) -> AnyElement {
        let title = heading("globe", "Browser", cx).into_any_element();
        let body = match &self.browser {
            Some(browser) => browser.clone().into_any_element(),
            None => div().into_any_element(),
        };
        self.frame(title, Vec::new(), controls, cx)
            .child(body)
            .into_any_element()
    }

    fn terminal_view(&mut self, cwd: &str, controls: f32, cx: &mut Context<Self>) -> AnyElement {
        let name = basename(cwd);
        let label = if name.is_empty() {
            "Terminal".to_owned()
        } else {
            name.to_owned()
        };
        let title = heading("square-terminal", label, cx).into_any_element();
        let mut actions = Vec::new();
        if let Some(term) = self.terminal.clone() {
            let term_clear = term.clone();
            actions.push(
                widgets::icon_button("terminal-clear", "trash-2", "Clear", cx)
                    .on_click(move |_, _, cx| {
                        term_clear.update(cx, |t, cx| t.clear(cx));
                    })
                    .into_any_element(),
            );
            actions.push(
                widgets::icon_button("terminal-restart", "refresh-cw", "Restart", cx)
                    .on_click(move |_, _, cx| {
                        term.update(cx, |t, cx| {
                            t.restart();
                            cx.notify();
                        });
                    })
                    .into_any_element(),
            );
        }
        let body = match &self.terminal {
            Some(term) => term.clone().into_any_element(),
            None => div().into_any_element(),
        };
        self.frame(title, actions, controls, cx)
            .child(body)
            .into_any_element()
    }
}

impl Render for Drawer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let controls = chrome::end_inset(chrome::Slot::Drawer, self.model.read(cx));
        self.body(controls, window, cx)
    }
}

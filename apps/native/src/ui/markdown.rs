//! Markdown views, one parsed state per piece of text, updated in place while it streams.
//! The source is rewritten by `verre_client::markdown` before the renderer sees it.

use std::{
    collections::{HashMap, VecDeque},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};

use gpui_kit::base::text::{TextView, TextViewStyle};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    menu::{PopupMenu, PopupMenuItem},
    text::{CaretAffinity, MarkdownExtensions, SelectionFormat, TextViewState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    markdown::{
        FileTarget, Files, LinkTarget, display, is_absolute_path, link_target, table_columns,
        within,
    },
    open_with::{self, OpenWith},
    outline::{self, ALERTS},
};
use verre_proto::rpc::OpenTarget;

use super::{
    drawer::Drawer,
    timeline::TimelineView,
    widgets::{self, dp},
};
use crate::{
    model::{Model, ModelEvent},
    theme,
};

/// Parsed documents kept for recently shown rows.
const KEPT: usize = 400;

/// Code wrap chosen on one block: follow the setting, wrap, or scroll.
const WRAP_SETTING: u8 = 0;
const WRAP_ON: u8 = 1;
const WRAP_OFF: u8 = 2;

/// Up to this many columns a table wraps its cells into the chat's width; past it the cells would
/// get too narrow to read, so the table scrolls sideways.
const WRAPPED_COLUMNS: usize = 6;

#[derive(Clone)]
pub struct Parsed {
    pub state: Entity<TextViewState>,
    /// The text as written.
    text: Arc<str>,
    wrap: Arc<AtomicU8>,
    /// Where the shown source ends, for a caret after it.
    pub end: usize,
    /// Holds task checkboxes, whose border the list markers' colour draws.
    tasks: bool,
    /// Holds tags `outline` let through.
    tags: bool,
    /// Holds a table with too many columns to wrap.
    wide_table: bool,
    /// Still arriving: diagrams and charts wait for the rest.
    pub streaming: bool,
}

struct Kept {
    parsed: Parsed,
    files: Files,
    /// The size of the interface the text was laid out at.
    scale: f32,
}

#[derive(Default)]
pub struct MarkdownCache {
    states: HashMap<String, Kept>,
    recent: VecDeque<String>,
}

/// What a piece of text is, for the rules that apply to it.
#[derive(Clone, Copy)]
pub struct Source {
    /// Agent answers carry citation marks.
    pub agent: bool,
    /// Which paths link to files; relative ones only in a thread with a folder.
    pub files: Files,
}

impl MarkdownCache {
    /// The state already kept for `key`.
    pub fn get(&self, key: &str) -> Option<Entity<TextViewState>> {
        self.states.get(key).map(|kept| kept.parsed.state.clone())
    }

    /// The text whose parse has not come out yet.
    pub fn parsing(&self, key: &str, cx: &App) -> Option<&str> {
        let parsed = &self.states.get(key)?.parsed;
        parsed.state.read(cx).is_parsing().then_some(&*parsed.text)
    }

    /// The state showing `text` under `key`, parsing only what changed.
    pub fn parsed(&mut self, key: &str, text: &str, source: Source, cx: &mut App) -> Parsed {
        let scale = theme::scale(cx);
        if let Some(kept) = self.states.get_mut(key) {
            // The kit keeps measured lines through a change of size alone.
            if std::mem::replace(&mut kept.scale, scale) != scale {
                kept.parsed
                    .state
                    .update(cx, |state, cx| state.invalidate_inline_layout(cx));
            }
            if &*kept.parsed.text != text || kept.files != source.files {
                let before = display(&kept.parsed.text, source.agent, kept.files);
                let after = display(text, source.agent, source.files);
                let appended = after.strip_prefix(before.as_str());
                kept.parsed.state.update(cx, |state, cx| match appended {
                    Some(appended) => state.push_str(appended, cx),
                    None => state.set_text(&after, cx),
                });
                kept.parsed.end = after.trim_end().len();
                kept.parsed.tasks = has_tasks(&after);
                kept.parsed.tags = outline::has_tags(&after);
                kept.parsed.wide_table = table_columns(&after) > WRAPPED_COLUMNS;
                kept.parsed.text = text.into();
                kept.files = source.files;
            }
            return kept.parsed.clone();
        }
        let shown = display(text, source.agent, source.files);
        let end = shown.trim_end().len();
        let tasks = has_tasks(&shown);
        let tags = outline::has_tags(&shown);
        let wide_table = table_columns(&shown) > WRAPPED_COLUMNS;
        let state = cx.new(|cx| TextViewState::markdown(&shown, cx).hit_testable(true));
        let parsed = Parsed {
            state,
            text: text.into(),
            wrap: Arc::new(AtomicU8::new(WRAP_SETTING)),
            end,
            tasks,
            tags,
            wide_table,
            streaming: false,
        };
        self.states.insert(
            key.to_owned(),
            Kept {
                parsed: parsed.clone(),
                files: source.files,
                scale,
            },
        );
        self.recent.push_back(key.to_owned());
        while self.recent.len() > KEPT {
            if let Some(old) = self.recent.pop_front() {
                self.states.remove(&old);
            }
        }
        parsed
    }
}

fn has_tasks(source: &str) -> bool {
    source.lines().any(|line| {
        let line = line.trim_start_matches(|c: char| {
            c.is_whitespace()
                || c.is_ascii_digit()
                || matches!(c, '-' | '*' | '+' | '.' | ')' | '>')
        });
        ["[ ]", "[x]", "[X]"]
            .iter()
            .any(|mark| line.starts_with(mark))
    })
}

/// Opens web and mail links in the system browser.
pub fn open_link(url: &str, cx: &mut App) {
    if link_target(url, false) == LinkTarget::Web {
        cx.open_url(url);
    }
}

fn copy(model: &Entity<Model>, text: String, cx: &mut App) {
    super::actions::copy(model, &text, cx);
}

/// What the file links of one thread need to act.
#[derive(Clone)]
pub struct Links {
    pub model: Entity<Model>,
    pub cwd: Option<String>,
    /// The thread the text is from, whose agent may have worked in another folder.
    pub thread: Option<String>,
    /// The path of the document the text is, whose links lead from its folder.
    pub document: Option<String>,
    /// What scrolls the text, for links to another part of it.
    pub scroller: Option<Scroller>,
}

#[derive(Clone)]
pub enum Scroller {
    Timeline(WeakEntity<TimelineView>),
    Drawer(WeakEntity<Drawer>),
}

impl Scroller {
    /// Scrolls until `line`, in window coordinates, is near the top.
    fn show(&self, line: Bounds<Pixels>, cx: &mut App) {
        let _ = match self {
            Self::Timeline(timeline) => {
                timeline.update(cx, |timeline, cx| timeline.show_line(line, cx))
            }
            Self::Drawer(drawer) => drawer.update(cx, |drawer, cx| drawer.show_line(line, cx)),
        };
    }
}

/// Frames a jump waits for its heading to be drawn.
const JUMP_FRAMES: u32 = 30;

/// Brings the heading `url` leads to near the top.
fn jump(
    state: &Entity<TextViewState>,
    url: &str,
    scroller: Scroller,
    window: &mut Window,
    cx: &mut App,
) {
    let text = state.read(cx).rendered_text();
    let Some(offset) = outline::heading_offset(text.source(), url) else {
        return;
    };
    if let Some(range) = text.range_for_source(offset..offset + 1) {
        state.update(cx, |state, cx| {
            let _ = state.reveal_range(range.start..range.start, cx);
        });
    }
    land(state.downgrade(), offset, scroller, 0, window);
}

/// Waits for the text at `offset` to be drawn, then scrolls it into place.
fn land(
    state: WeakEntity<TextViewState>,
    offset: usize,
    scroller: Scroller,
    frame: u32,
    window: &mut Window,
) {
    window.on_next_frame(move |window, cx| {
        let line = state.read_with(cx, |state, _| {
            state.bounds_for_source_offset(offset, CaretAffinity::Downstream)
        });
        match line {
            Ok(Some(line)) if frame > 0 => scroller.show(line, cx),
            Ok(_) if frame < JUMP_FRAMES => {
                land(state, offset, scroller, frame + 1, window);
                window.refresh();
            }
            _ => {}
        }
    });
}

impl Links {
    pub fn new(model: &Entity<Model>, cwd: Option<String>) -> Self {
        Self {
            model: model.clone(),
            cwd,
            thread: None,
            document: None,
            scroller: None,
        }
    }

    /// What a click on `url` does here.
    pub(super) fn target(&self, url: &str) -> LinkTarget {
        match &self.document {
            Some(document) => link_target(&outline::beside(document, url), true),
            None => link_target(url, self.cwd.is_some()),
        }
    }

    /// The thread's folder and home, resolved for one reference.
    pub(super) fn place(&self, target: &FileTarget, cx: &App) -> (String, String) {
        let store = &self.model.read(cx).store;
        let home = store
            .app
            .as_ref()
            .map(|app| app.home_dir.clone())
            .unwrap_or_default();
        let path = verre_client::markdown::resolve_home(&target.path, &home);
        let cwd = self.cwd.clone().unwrap_or_default();
        if !is_absolute_path(&target.path) {
            return (cwd, path);
        }
        // Another machine reads by the path in the project.
        match within(&path, &cwd).filter(|_| !self.local(cx)) {
            Some(inside) => (cwd, inside.to_owned()),
            None => (String::new(), path),
        }
    }

    /// Whether the files are on the machine this runs on.
    fn local(&self, cx: &App) -> bool {
        let app = &self.model.read(cx).store.app;
        !app.as_ref().is_some_and(|app| app.remote_client)
    }

    pub(super) fn open_with(&self, target: &FileTarget, with: OpenWith, cx: &mut App) {
        let (cwd, path) = self.place(target, cx);
        let external = match with {
            OpenWith::Copy => return copy(&self.model, target.path.clone(), cx),
            OpenWith::Preview => None,
            OpenWith::Default => Some(OpenTarget::Default),
            OpenWith::Editor => Some(OpenTarget::Editor),
            OpenWith::Reveal => Some(OpenTarget::Folder),
        };
        let line = target.line;
        let follow = self.document.is_some();
        let thread = self.thread.clone();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| match external {
                Some(target) => {
                    let line = line.filter(|_| target == OpenTarget::Editor);
                    store.open_file(&cwd, target, &path, line, thread.as_deref())
                }
                None => store.open_preview(cwd, path, line, thread, follow),
            })
        });
    }

    /// What can be done with a file, and the words for it.
    pub(super) fn offered(&self, file: &FileTarget, cx: &App) -> Vec<(OpenWith, &'static str)> {
        let (_, path) = self.place(file, cx);
        let store = &self.model.read(cx).store;
        open_with::choices(&path, self.local(cx))
            .into_iter()
            .map(|with| (with, store.tr(with.label(&path))))
            .collect()
    }

    pub(super) fn open_file(&self, target: &FileTarget, edit: bool, cx: &mut App) {
        let (_, path) = self.place(target, cx);
        self.open_with(target, open_with::click(&path, self.local(cx), edit), cx);
    }

    pub(super) fn menu(&self, at: Point<Pixels>, target: LinkTarget, url: String, cx: &mut App) {
        let links = self.clone();
        let store = &self.model.read(cx).store;
        match target {
            LinkTarget::Web => {
                let (browser, copy_link) = (store.tr("open.browser"), store.tr("open.copyLink"));
                self.show(at, cx, move |menu| {
                    let (open, model) = (url.clone(), links.model.clone());
                    let copied = url.clone();
                    menu.label(short(&url))
                        .item(
                            PopupMenuItem::new(browser)
                                .icon(widgets::lucide("external-link"))
                                .on_click(move |_, _, cx| cx.open_url(&open)),
                        )
                        .item(
                            PopupMenuItem::new(copy_link)
                                .icon(widgets::lucide("copy"))
                                .on_click(move |_, _, cx| copy(&model, copied.clone(), cx)),
                        )
                });
            }
            LinkTarget::File(file) => {
                let items = self.offered(&file, cx);
                self.show(at, cx, move |menu| {
                    let menu = menu.label(short(&file.label()));
                    items.iter().fold(menu, |menu, (with, label)| {
                        let (links, file, with) = (links.clone(), file.clone(), *with);
                        let menu = if with == OpenWith::Copy {
                            menu.separator()
                        } else {
                            menu
                        };
                        menu.item(
                            PopupMenuItem::new(*label)
                                .icon(widgets::lucide(with.icon()))
                                .on_click(move |_, _, cx| links.open_with(&file, with, cx)),
                        )
                    })
                });
            }
            LinkTarget::Citation(_) | LinkTarget::Anchor | LinkTarget::Inert => {}
        }
    }

    /// The menu of a file named by its path alone.
    pub(super) fn file_menu(&self, at: Point<Pixels>, path: &str, cx: &mut App) {
        let file = FileTarget {
            path: path.to_owned(),
            line: None,
        };
        self.menu(at, LinkTarget::File(file), String::new(), cx);
    }

    pub(super) fn show(
        &self,
        at: Point<Pixels>,
        cx: &mut App,
        build: impl Fn(PopupMenu) -> PopupMenu + 'static,
    ) {
        let build: crate::model::MenuBuilder = Rc::new(move |menu, _, _| build(menu));
        self.model.update(cx, |_, cx| {
            cx.emit(ModelEvent::Menu(at, build));
        });
    }

    fn click(
        &self,
        url: &str,
        state: &Entity<TextViewState>,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut App,
    ) {
        let target = self.target(url);
        let (right, edit) = match event {
            ClickEvent::Mouse(click) => (
                click.up.button == MouseButton::Right,
                click.up.modifiers.control || click.up.modifiers.platform,
            ),
            _ => (false, false),
        };
        if right {
            self.menu(event.position(), target, url.to_owned(), cx);
            return;
        }
        match target {
            LinkTarget::Web => {
                #[cfg(windows)]
                if !edit {
                    let next = url.to_owned();
                    self.model.update(cx, |model, cx| {
                        model.act(cx, |store| {
                            store.open_drawer(verre_client::store::RightDrawer::Browser {
                                url: next,
                            });
                        });
                    });
                    return;
                }
                cx.open_url(url);
            }
            LinkTarget::File(file) => self.open_file(&file, edit, cx),
            LinkTarget::Anchor => {
                if let Some(scroller) = self.scroller.clone() {
                    jump(state, url, scroller, window, cx);
                }
            }
            LinkTarget::Citation(_) | LinkTarget::Inert => {}
        }
    }
}

/// The box of an alert, with its title: the icon, its name and its colour as on the web.
fn alert(name: &'static str, model: &Entity<Model>, cx: &App) -> Div {
    let (icon, title, color) = match name {
        "tip" => ("lightbulb", "markdown.tip", "successForeground"),
        "important" => ("message-square-warning", "markdown.important", "primary"),
        "warning" => ("triangle-alert", "markdown.warning", "warningForeground"),
        "caution" => ("octagon-alert", "markdown.caution", "errorForeground"),
        _ => ("info", "markdown.note", "infoForeground"),
    };
    let color = theme::color(cx, color);
    div()
        .flex()
        .flex_col()
        .border_l_2()
        .border_color(color)
        .pl(dp(12.8))
        .child(
            div()
                .flex()
                .items_center()
                .gap(rems(0.4))
                .pb(rems(0.25))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(widgets::icon(icon, 14., color))
                .child(model.read(cx).store.tr(title)),
        )
}

/// A menu header that does not widen the menu past the window.
fn short(text: &str) -> SharedString {
    const KEPT: usize = 60;
    let count = text.chars().count();
    if count <= KEPT {
        return text.to_owned().into();
    }
    let tail: String = text.chars().skip(count - KEPT + 1).collect();
    format!("…{tail}").into()
}

/// The size of text around the conversation, at 100%.
pub const SMALL: f32 = 14.;

/// The text of `parsed` at `size` pixels at 100%, its links acting in `links`.
pub fn view(parsed: &Parsed, links: &Links, size: f32, cx: &App) -> TextView {
    let dark = theme::is_dark(cx);
    let border = theme::color(cx, "border");
    let foreground = theme::color(cx, "foreground");
    let muted = theme::color(cx, "mutedForeground");
    let model = links.model.read(cx);
    let wrap = match parsed.wrap.load(Ordering::Relaxed) {
        WRAP_ON => true,
        WRAP_OFF => false,
        _ => model.store.ui.code_wrap,
    };
    let zoom = model.store.ui.ui_zoom as f32;
    let chat = model.store.ui.chat_font_size as f32 * zoom;
    let wrap_label = model
        .store
        .tr(if wrap { "code.unwrap" } else { "code.wrap" });
    // T3 Code's code frame, with room for the header of language and buttons.
    let mut code_block = StyleRefinement::default()
        .bg(if dark {
            theme::color(cx, "input").opacity(0.32)
        } else {
            theme::color(cx, "muted")
        })
        .border_1()
        .border_color(if dark {
            transparent_black()
        } else {
            border.opacity(0.7)
        })
        .rounded(dp(8.))
        .pt(dp(38.))
        .px(dp(14.4))
        .pb(dp(12.8))
        .text_size(px(chat * 0.9))
        .line_height(relative(1.55));
    if !wrap {
        code_block.overflow.x = Some(Overflow::Scroll);
        code_block.text.white_space = Some(WhiteSpace::Nowrap);
    }
    // Lines under the rows only, the first column at the text's edge, as on the web.
    let mut table = StyleRefinement::default()
        .border_0()
        .border_b_1()
        .rounded(px(0.))
        .bg(transparent_black())
        .mx(dp(-12.))
        .w_auto()
        .text_size(px(chat * 0.9));
    if parsed.wide_table {
        table.overflow.x = Some(Overflow::Scroll);
        // Room for the scrollbar under the last row.
        table = table.pb(dp(12.));
    }
    let table_owner = links.model.clone();
    let (written, shown) = (parsed.text.clone(), parsed.state.clone());
    // The kit's own style, on its public base view: the component wrapper cannot set the muted
    // colour, which the kit also gives checked task items, and the web keeps those in text colour.
    let kit = cx.theme();
    let tasks_text = if parsed.tasks {
        kit.foreground
    } else {
        kit.muted_foreground
    };
    let style = TextViewStyle::default()
        .with_foreground(kit.foreground)
        .with_muted_foreground(tasks_text)
        .with_link(kit.link)
        .with_link_hover(kit.link_hover)
        .with_selection(kit.selection)
        .with_code_background(kit.muted)
        .with_border(kit.border)
        .with_table(table)
        .with_table_head(
            StyleRefinement::default()
                .text_color(kit.table_head_foreground)
                .font_weight(FontWeight::SEMIBOLD)
                .bg(transparent_black())
                .py(dp(1.6))
                .border_color(border),
        )
        // Cells start at the top of their row, with no lines between columns.
        .with_table_cell(
            StyleRefinement::default()
                .justify_start()
                // Said outright, or the kit measures its columns without the zoom, and whole, or
                // rounding takes room from text that just fits.
                .px(px((12. * zoom).round()))
                .py(dp(7.2))
                .border_color(transparent_black()),
        )
        .with_table_row_hover(kit.table_hover)
        .with_code_block(code_block)
        .with_inline_code(HighlightStyle {
            background_color: Some(kit.accent),
            ..Default::default()
        })
        .with_paragraph_gap(rems(0.65))
        .with_heading(move |level| {
            let size = px(chat
                * match level {
                    1 => 1.43,
                    2 => 1.29,
                    3 => 1.14,
                    _ => 1.,
                });
            let heading = StyleRefinement::default().text_size(size);
            if level >= 6 {
                heading.text_color(muted)
            } else {
                heading
            }
        })
        .with_dark(kit.is_dark());
    let markers = if parsed.tasks {
        muted
    } else {
        foreground.opacity(0.85)
    };
    let clicks = links.clone();
    let tooltips = links.clone();
    let clicked = parsed.state.clone();
    let mut base = MarkdownExtensions::default().raw_html(parsed.tags);
    for name in ALERTS {
        let model = links.model.clone();
        base = base.block_surface(name, move |_, cx| alert(name, &model, cx));
    }
    let language_font = super::rows::mono(cx);
    let choice = parsed.wrap.clone();
    let drawer = match &links.scroller {
        Some(scroller @ Scroller::Drawer(_)) => Some(scroller.clone()),
        _ => None,
    };
    TextView::new(&parsed.state)
        // In pixels: the kit takes lines set at the same size in rems for unchanged after a zoom.
        .text_size(px(size * zoom))
        .selectable(true)
        // A copied selection is the text as shown, as in the web app.
        .selection_format(SelectionFormat::Plain)
        // Tags an agent writes are shown, never interpreted, but for the few `outline` lets through.
        .markdown_extensions(super::rich::extensions(
            base,
            parsed.state.entity_id(),
            links,
            parsed.streaming,
        ))
        // `picture` draws them; what it leaves is never fetched.
        .image_source(|_| ImageSource::Resource(Resource::Embedded(SharedString::default())))
        .style(style)
        .list_style(StyleRefinement::default().text_color(markers))
        .blockquote_style(StyleRefinement::default().text_color(muted))
        .inline_code_style(
            StyleRefinement::default()
                .bg(foreground.opacity(0.09))
                .rounded(dp(4.)),
        )
        .on_link_click(move |url, event, window, cx| {
            // The release of a drag that selected text is not a click.
            if !window.default_prevented() {
                clicks.click(url, &clicked, event, window, cx)
            }
        })
        .table_actions(move |data, window, cx| {
            super::table_copy::menu(data, &written, &shown, &table_owner, window, cx)
        })
        .link_tooltip(move |url, window, cx| {
            let text = match tooltips.target(url) {
                LinkTarget::File(file) => file.label(),
                LinkTarget::Citation(sources) => sources,
                LinkTarget::Web | LinkTarget::Anchor | LinkTarget::Inert => url.to_string(),
            };
            Tooltip::new(text).build(window, cx)
        })
        .code_block_actions(move |block, _, _| {
            let code = block.code();
            let lang = block.lang().unwrap_or_default();
            let choice = choice.clone();
            let chosen = choice.load(Ordering::Relaxed) != WRAP_SETTING;
            div()
                .flex()
                .items_center()
                .gap(dp(2.))
                .child(
                    div()
                        .mr(dp(6.))
                        .font_family(language_font.clone())
                        .text_size(dp(11.))
                        .text_color(foreground.opacity(0.72))
                        .child(lang),
                )
                .child(
                    Button::new("wrap-code")
                        .xsmall()
                        .map(|b| if chosen { b.secondary() } else { b.ghost() })
                        .text_color(muted)
                        .icon(widgets::lucide("text-wrap"))
                        .tooltip(wrap_label)
                        .on_click(move |_, window, _| {
                            let next = if wrap { WRAP_OFF } else { WRAP_ON };
                            choice.store(next, Ordering::Relaxed);
                            window.refresh();
                        }),
                )
                .child(Clipboard::new("copy-code").value(code))
        })
        // The preview, unlike the conversation's list, does not follow the view's own jumps.
        .when_some(drawer, |view, scroller| {
            view.on_reveal(move |line, _, cx| scroller.show(line, cx))
        })
}

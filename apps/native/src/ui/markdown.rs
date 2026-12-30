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
    text::{MarkdownExtensions, SelectionFormat, TextViewState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    markdown::{
        FileTarget, Files, LinkTarget, display, is_absolute_path, link_target, previewable,
    },
    store::RightDrawer,
};
use verre_proto::rpc::OpenTarget;

use super::widgets::{self, dp};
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
    wrap: Arc<AtomicU8>,
    /// Where the shown source ends, for a caret after it.
    pub end: usize,
    /// Holds task checkboxes, whose border the list markers' colour draws.
    tasks: bool,
    /// Holds a table with too many columns to wrap.
    wide_table: bool,
    /// Still arriving: diagrams and charts wait for the rest.
    pub streaming: bool,
}

struct Kept {
    parsed: Parsed,
    text: String,
    files: Files,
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

    /// The state showing `text` under `key`, parsing only what changed.
    pub fn parsed(&mut self, key: &str, text: &str, source: Source, cx: &mut App) -> Parsed {
        if let Some(kept) = self.states.get_mut(key) {
            if kept.text != text || kept.files != source.files {
                let before = display(&kept.text, source.agent, kept.files);
                let after = display(text, source.agent, source.files);
                let appended = after.strip_prefix(before.as_str());
                kept.parsed.state.update(cx, |state, cx| match appended {
                    Some(appended) => state.push_str(appended, cx),
                    None => state.set_text(&after, cx),
                });
                kept.parsed.end = after.trim_end().len();
                kept.parsed.tasks = has_tasks(&after);
                kept.parsed.wide_table = table_columns(&after) > WRAPPED_COLUMNS;
                kept.text = text.to_owned();
                kept.files = source.files;
            }
            return kept.parsed.clone();
        }
        let shown = display(text, source.agent, source.files);
        let end = shown.trim_end().len();
        let tasks = has_tasks(&shown);
        let wide_table = table_columns(&shown) > WRAPPED_COLUMNS;
        let state = cx.new(|cx| TextViewState::markdown(&shown, cx).hit_testable(true));
        let parsed = Parsed {
            state,
            wrap: Arc::new(AtomicU8::new(WRAP_SETTING)),
            end,
            tasks,
            wide_table,
            streaming: false,
        };
        self.states.insert(
            key.to_owned(),
            Kept {
                parsed: parsed.clone(),
                text: text.to_owned(),
                files: source.files,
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

/// The most columns a table in `source` has, read off the line of dashes under its header.
fn table_columns(source: &str) -> usize {
    source
        .lines()
        .filter_map(|line| {
            let line = line.trim_start_matches(['>', ' ', '\t']).trim_end();
            let dashes = line.contains('|')
                && line.contains('-')
                && line
                    .chars()
                    .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'));
            dashes.then(|| line.trim_matches('|').split('|').count())
        })
        .max()
        .unwrap_or(0)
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
}

impl Links {
    /// The thread's folder and home, resolved for one reference.
    fn place(&self, target: &FileTarget, cx: &App) -> (String, String) {
        let store = &self.model.read(cx).store;
        let home = store
            .app
            .as_ref()
            .map(|app| app.home_dir.clone())
            .unwrap_or_default();
        let path = verre_client::markdown::resolve_home(&target.path, &home);
        let cwd = if is_absolute_path(&target.path) {
            String::new()
        } else {
            self.cwd.clone().unwrap_or_default()
        };
        (cwd, path)
    }

    fn preview(&self, target: &FileTarget, cx: &mut App) {
        let (cwd, path) = self.place(target, cx);
        let line = target.line;
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.open_drawer(RightDrawer::Preview { cwd, path, line })
            })
        });
    }

    /// Shows the folder holding the file, or opens it in the editor.
    fn external(&self, target: &FileTarget, open: OpenTarget, cx: &mut App) {
        let (cwd, path) = self.place(target, cx);
        let line = target.line.filter(|_| open == OpenTarget::Editor);
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.open_external(&cwd, open, Some(&path), line)
            })
        });
    }

    pub(super) fn open_file(&self, target: &FileTarget, edit: bool, cx: &mut App) {
        let (_, path) = self.place(target, cx);
        if verre_client::markdown::is_network_path(&path) {
            copy(&self.model, target.path.clone(), cx);
            return;
        }
        let can_preview = previewable(&target.path);
        if can_preview && edit {
            self.external(target, OpenTarget::Editor, cx);
        } else if can_preview && !target.path.ends_with(['/', '\\']) {
            self.preview(target, cx);
        } else {
            self.external(target, OpenTarget::Folder, cx);
        }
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
                let labels = (
                    store.tr("open.preview"),
                    store.tr("open.editor"),
                    store.tr("open.reveal"),
                    store.tr("open.copyFilePath"),
                );
                self.show(at, cx, move |menu| {
                    let can_preview = previewable(&file.path);
                    let mut menu = menu.label(short(&file.label()));
                    if can_preview && !file.path.ends_with(['/', '\\']) {
                        let (links, file) = (links.clone(), file.clone());
                        menu = menu.item(
                            PopupMenuItem::new(labels.0)
                                .icon(widgets::lucide("eye"))
                                .on_click(move |_, _, cx| links.preview(&file, cx)),
                        );
                    }
                    if can_preview {
                        let (links, file) = (links.clone(), file.clone());
                        menu = menu.item(
                            PopupMenuItem::new(labels.1)
                                .icon(widgets::lucide("code"))
                                .on_click(move |_, _, cx| {
                                    links.external(&file, OpenTarget::Editor, cx)
                                }),
                        );
                    }
                    let (reveal, revealed) = (links.clone(), file.clone());
                    let (model, path) = (links.model.clone(), file.path.clone());
                    menu.item(
                        PopupMenuItem::new(labels.2)
                            .icon(widgets::lucide("folder-open"))
                            .on_click(move |_, _, cx| {
                                reveal.external(&revealed, OpenTarget::Folder, cx)
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(labels.3)
                            .icon(widgets::lucide("copy"))
                            .on_click(move |_, _, cx| copy(&model, path.clone(), cx)),
                    )
                });
            }
            LinkTarget::Citation(_) | LinkTarget::Inert => {}
        }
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

    fn click(&self, url: &str, event: &ClickEvent, cx: &mut App) {
        let target = link_target(url, self.cwd.is_some());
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
            LinkTarget::Web => cx.open_url(url),
            LinkTarget::File(file) => self.open_file(&file, edit, cx),
            LinkTarget::Citation(_) | LinkTarget::Inert => {}
        }
    }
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

/// The text of `parsed`, its links acting in `links`.
pub fn view(parsed: &Parsed, links: &Links, cx: &App) -> TextView {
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
    let chat = (model.store.ui.chat_font_size * model.store.ui.ui_zoom) as f32;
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
    let cwd = links.cwd.is_some();
    let language_font = super::rows::mono(cx);
    let choice = parsed.wrap.clone();
    TextView::new(&parsed.state)
        .selectable(true)
        // A copied selection is the text as shown, as in the web app.
        .selection_format(SelectionFormat::Plain)
        // Tags an agent writes are shown, never interpreted.
        .markdown_extensions(super::rich::extensions(
            MarkdownExtensions::default().raw_html(false),
            parsed.state.entity_id(),
            links,
            parsed.streaming,
        ))
        // Nothing a document names is ever fetched.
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
                clicks.click(url, event, cx)
            }
        })
        .table_actions(move |data, window, cx| {
            super::table_copy::menu(data, &table_owner, window, cx)
        })
        .link_tooltip(move |url, window, cx| {
            let text = match link_target(url, cwd) {
                LinkTarget::File(file) => file.label(),
                LinkTarget::Citation(sources) => sources,
                LinkTarget::Web | LinkTarget::Inert => url.to_string(),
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_the_columns_of_the_widest_table() {
        assert_eq!(table_columns("a | b\n--- a rule ---\n---\n"), 0);
        assert_eq!(table_columns("| a | b |\n|---|:-:|\n| 1 | 2 |"), 2);
        assert_eq!(table_columns("> a | b | c\n> --- | --- | ---"), 3);
        let wide = format!("{}\n{}|", "| h ".repeat(8), "| --- ".repeat(8));
        assert_eq!(table_columns(&format!("|a|b|\n|-|-|\n\n{wide}")), 8);
    }
}

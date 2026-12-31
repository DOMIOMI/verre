//! Diff, terminal, JSON and plain tool output (`apps/web/src/components/chat/ToolDetails.tsx`),
//! with syntax colours from the grammars the Markdown view uses.

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    rc::Rc,
    sync::LazyLock,
    time::Duration,
};

use super::timeline_select::Slot;
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::{ActiveTheme as _, button::Button, clipboard::Clipboard};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxSet};
use verre_client::selection::shown;
use verre_client::terminal::{self, Color};
use verre_client::{
    format::{relative_to_cwd, reveal_hidden},
    markdown::FileTarget,
    open_with::OpenWith,
    timeline::{DiffLine, DiffRow, LineKind, diff_lines, diff_rows, unwrap_shell},
};
use verre_proto::ToolContent;

use super::{
    markdown::Links,
    widgets::{self, dp},
};
use crate::{model::Model, theme};

/// Longer code stays plain, as in the web app.
const HIGHLIGHT_LIMIT: usize = 60_000;
/// Highlighted lines and parsed diffs kept before starting over.
const KEPT_LINES: usize = 4000;
const KEPT_DIFFS: usize = 200;

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

type Spans = Rc<[(Range<usize>, &'static str)]>;

thread_local! {
    static LINES: RefCell<HashMap<u64, Spans>> = RefCell::default();
    static DIFFS: RefCell<HashMap<u64, Rc<Diff>>> = RefCell::default();
    static BOXES: RefCell<HashMap<String, Rc<DiffBox>>> = RefCell::default();
}

/// The languages the web highlights, by the name a file or a fence gives them.
fn grammar(lang: &str) -> Option<&'static str> {
    Some(match lang.to_ascii_lowercase().as_str() {
        "bash" | "sh" | "shell" | "zsh" | "console" => "sh",
        "css" => "css",
        "diff" | "patch" => "diff",
        "go" => "go",
        "ini" => "ini",
        "toml" => "toml",
        "javascript" | "js" | "jsx" | "mjs" => "js",
        "json" | "jsonl" => "json",
        "markdown" | "md" => "md",
        "powershell" | "ps1" | "pwsh" => "ps1",
        "python" | "py" => "py",
        "rust" | "rs" => "rs",
        "sql" => "sql",
        "typescript" | "ts" => "ts",
        "tsx" => "tsx",
        "html" => "html",
        "xml" | "svg" => "xml",
        "yaml" | "yml" => "yaml",
        _ => return None,
    })
}

/// The theme's name for a TextMate scope.
fn semantic(scope: Scope) -> Option<&'static str> {
    const NAMES: [(&str, &str); 14] = [
        ("comment", "comment"),
        ("string", "string"),
        ("constant.numeric", "number"),
        ("constant.language", "boolean"),
        ("constant", "constant"),
        ("keyword.operator", "operator"),
        ("keyword", "keyword"),
        ("storage", "keyword"),
        ("entity.name.function", "function"),
        ("support.function", "function"),
        ("entity.name.tag", "tag"),
        ("entity.other.attribute-name", "attribute"),
        ("entity.name", "type"),
        ("support", "type"),
    ];
    let scope = scope.build_string();
    NAMES
        .iter()
        .find(|(prefix, _)| scope.starts_with(prefix))
        .map(|(_, name)| *name)
}

fn parse(grammar: &str, line: &str) -> Vec<(Range<usize>, &'static str)> {
    let Some(syntax) = SYNTAXES.find_syntax_by_token(grammar) else {
        return Vec::new();
    };
    let text = format!("{line}\n");
    let Ok(operations) = ParseState::new(syntax).parse_line(&text, &SYNTAXES) else {
        return Vec::new();
    };
    let mut scopes = ScopeStack::new();
    let mut spans: Vec<(Range<usize>, &'static str)> = Vec::new();
    let mut at = 0;
    let end = std::iter::once((line.len(), None));
    for (next, operation) in operations
        .into_iter()
        .map(|(next, operation)| (next, Some(operation)))
        .chain(end)
    {
        let next = next.min(line.len());
        if next > at
            && let Some(name) = scopes.as_slice().iter().rev().find_map(|s| semantic(*s))
        {
            spans.push((at..next, name));
        }
        if let Some(operation) = operation {
            let _ = scopes.apply(&operation);
        }
        at = at.max(next);
    }
    spans
}

/// Highlight names of one line, parsed once.
fn spans(grammar: &'static str, line: &str) -> Spans {
    let mut hasher = DefaultHasher::new();
    (grammar, line).hash(&mut hasher);
    let key = hasher.finish();
    if let Some(found) = LINES.with_borrow(|lines| lines.get(&key).cloned()) {
        return found;
    }
    let found: Spans = parse(grammar, line).into();
    LINES.with_borrow_mut(|lines| {
        if lines.len() >= KEPT_LINES {
            lines.clear();
        }
        lines.insert(key, found.clone());
    });
    found
}

/// Theme colours for `line`, shifted by where it starts in its text.
fn styles(
    grammar: &'static str,
    line: &str,
    offset: usize,
    cx: &App,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let syntax = &cx.theme().highlight_theme.style.syntax;
    spans(grammar, line)
        .iter()
        .filter_map(|(range, name)| {
            Some((
                range.start + offset..range.end + offset,
                syntax.style(name)?,
            ))
        })
        .collect()
}

pub struct Diff {
    pub lines: Vec<DiffLine>,
    added: usize,
    removed: usize,
    /// The longest line, which keeps a box as wide as all of them while only some are drawn.
    longest: SharedString,
}

/// Rows of a diff drawn or left out together, and how tall one line is before it is measured.
const PART: usize = 20;
const LINE_HEIGHT: f32 = 18.;
/// Drawn beyond each edge of a box, so that scrolling does not show it empty.
const MARGIN: f32 = 240.;
const KEPT_BOXES: usize = 400;

/// What one diff on screen remembers between frames.
struct DiffBox {
    diff: Rc<Diff>,
    scroll: ScrollHandle,
    /// Unchanged stretches the reader opened, by where they start.
    opened: RefCell<HashSet<usize>>,
    /// Measured heights of the parts drawn so far.
    heights: RefCell<HashMap<usize, Pixels>>,
    rem: Cell<Pixels>,
}

fn diff_box(key: &str, diff: &Rc<Diff>) -> Rc<DiffBox> {
    BOXES.with_borrow_mut(|boxes| {
        if let Some(found) = boxes.get(key)
            && Rc::ptr_eq(&found.diff, diff)
        {
            return found.clone();
        }
        // A newer version of the same diff keeps the place the reader is at.
        let scroll = boxes.remove(key).map(|old| old.scroll.clone());
        if boxes.len() >= KEPT_BOXES {
            boxes.clear();
        }
        let new = Rc::new(DiffBox {
            diff: diff.clone(),
            scroll: scroll.unwrap_or_default(),
            opened: RefCell::default(),
            heights: RefCell::default(),
            rem: Cell::new(px(16.)),
        });
        boxes.insert(key.to_owned(), new.clone());
        new
    })
}

/// The lines of a diff, computed once.
pub fn diff(content: &ToolContent) -> Rc<Diff> {
    let mut hasher = DefaultHasher::new();
    if let ToolContent::Diff {
        path,
        old_text,
        new_text,
        unified,
    } = content
    {
        (path, old_text, new_text, unified).hash(&mut hasher);
    }
    let key = hasher.finish();
    if let Some(found) = DIFFS.with_borrow(|diffs| diffs.get(&key).cloned()) {
        return found;
    }
    let mut lines = diff_lines(content);
    for line in &mut lines {
        if let Cow::Owned(shown) = reveal_hidden(&line.text) {
            line.text = shown;
        }
    }
    let count = |kind: LineKind| lines.iter().filter(|line| line.kind == kind).count();
    let found = Rc::new(Diff {
        added: count(LineKind::Add),
        removed: count(LineKind::Del),
        longest: lines
            .iter()
            .map(|line| line.text.as_str())
            .max_by_key(|text| text.len())
            .unwrap_or_default()
            .to_owned()
            .into(),
        lines,
    });
    DIFFS.with_borrow_mut(|diffs| {
        if diffs.len() >= KEPT_DIFFS {
            diffs.clear();
        }
        diffs.insert(key, found.clone());
    });
    found
}

/// Opens a file in the user's editor on the desktop, else copies its path.
pub fn open_file_button(id: SharedString, links: &Links, path: String, cx: &App) -> Button {
    let store = &links.model.read(cx).store;
    let remote = store.app.as_ref().is_some_and(|app| app.remote_client);
    let (icon, with) = if remote || links.cwd.is_none() {
        ("copy", OpenWith::Copy)
    } else {
        ("square-arrow-out-up-right", OpenWith::Editor)
    };
    let label = store.tr(with.label(&path));
    let links = links.clone();
    widgets::icon_button_xs(id, icon, label, cx).on_click(move |_, _, cx| {
        cx.stop_propagation();
        let path = path.clone();
        links.open_with(&FileTarget { path, line: None }, with, cx);
    })
}

/// Plain text that joins the conversation's selection when it is given a place in it.
fn selectable(
    select: Option<Slot>,
    text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
) -> AnyElement {
    match select {
        Some(slot) => slot.text(text, highlights).into_any_element(),
        None => StyledText::new(text)
            .with_highlights(highlights)
            .into_any_element(),
    }
}

fn panel(cx: &App) -> Div {
    div()
        .min_w_0()
        .rounded(dp(10.))
        .border_1()
        .border_color(theme::color(cx, "border"))
        .bg(theme::color(cx, "codeBackground"))
        .overflow_hidden()
}

fn header(cx: &App) -> Div {
    div()
        .flex()
        .gap(dp(8.))
        .px(dp(12.))
        .py(dp(6.))
        .border_b_1()
        .border_color(theme::color(cx, "border"))
        .text_xs()
}

fn scroll_box(id: String, height: f32) -> Stateful<Div> {
    div()
        .id(ElementId::Name(id.into()))
        .max_h(dp(height))
        .overflow_y_scroll()
}

fn mono_text(cx: &App) -> Div {
    div()
        .font_family(super::rows::mono(cx))
        .text_size(rems(12. / 16.))
        .line_height(dp(18.))
}

/// The copy button of a box too long to be drawn whole.
fn copy_whole(key: &str, whole: impl FnOnce() -> String, truncated: bool) -> Option<Clipboard> {
    truncated
        .then(|| Clipboard::new(SharedString::from(format!("copy-whole:{key}"))).value(whole()))
}

/// Finds what to highlight in a text.
pub type Mark<'a> = &'a dyn Fn(&str) -> Vec<(Range<usize>, HighlightStyle)>;

/// A diff with its file header; `bare` leaves the header to the caller.
#[allow(clippy::too_many_arguments)]
pub fn diff_block(
    key: &str,
    content: &ToolContent,
    links: &Links,
    bare: bool,
    select: Option<Slot>,
    mark: Mark,
    cx: &App,
) -> AnyElement {
    let ToolContent::Diff {
        path,
        old_text,
        unified,
        ..
    } = content
    else {
        return div().into_any_element();
    };
    let (model, cwd) = (&links.model, links.cwd.as_deref());
    let diff = diff(content);
    let wrap = model.read(cx).store.ui.code_wrap;
    let muted = theme::color(cx, "mutedForeground");
    let added = theme::color(cx, "diffAdditionForeground");
    let removed = theme::color(cx, "diffDeletionForeground");
    let language = path.rsplit('.').next().and_then(grammar);
    let head = (!bare).then(|| {
        let group = SharedString::from(format!("diff-head:{key}"));
        let new_file = old_text.is_none() && unified.as_deref().is_none_or(str::is_empty);
        let relative = reveal_hidden(&relative_to_cwd(path, cwd.unwrap_or_default())).into_owned();
        let marks = mark(&relative);
        let new_label = model.read(cx).store.tr("item.newFile");
        let (menu, named) = (links.clone(), path.clone());
        header(cx)
            .group(group.clone())
            .items_center()
            .on_mouse_down(MouseButton::Right, move |event, _, cx| {
                cx.stop_propagation();
                menu.file_menu(event.position, &named, cx)
            })
            .child(
                div().flex_1().min_w_0().child(widgets::with_tooltip(
                    div()
                        .id(ElementId::Name(format!("diff-path:{key}").into()))
                        .truncate()
                        .font_family(super::rows::mono(cx))
                        .child(StyledText::new(relative).with_highlights(marks)),
                    path.clone(),
                )),
            )
            .child(
                div()
                    .flex_none()
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .child(open_file_button(
                        format!("diff-open:{key}").into(),
                        links,
                        path.clone(),
                        cx,
                    )),
            )
            .when(new_file, |d| {
                d.child(div().text_color(muted).child(new_label))
            })
            .child(
                div()
                    .flex_none()
                    .flex()
                    .gap(dp(4.))
                    .font_family(super::rows::mono(cx))
                    .child(div().text_color(added).child(format!("+{}", diff.added)))
                    .child(
                        div()
                            .text_color(removed)
                            .child(format!("−{}", diff.removed)),
                    ),
            )
    });
    let body = if diff.lines.is_empty() {
        div()
            .px(dp(12.))
            .py(dp(8.))
            .text_xs()
            .text_color(muted)
            .child(model.read(cx).store.tr("changes.noText"))
            .into_any_element()
    } else {
        diff_lines_box(key, &diff, language, wrap, model, select, cx)
    };
    if bare {
        return div().min_w_0().child(body).into_any_element();
    }
    panel(cx).children(head).child(body).into_any_element()
}

fn diff_lines_box(
    key: &str,
    diff: &Rc<Diff>,
    language: Option<&'static str>,
    wrap: bool,
    model: &Entity<Model>,
    select: Option<Slot>,
    cx: &App,
) -> AnyElement {
    let kept = diff_box(key, diff);
    let rows = diff_rows(&diff.lines, &kept.opened.borrow());
    // Each line's place in the block's text, which joins them without the gutter.
    let mut next = 0;
    let bases: Vec<usize> = diff
        .lines
        .iter()
        .map(|line| {
            let base = next;
            next += line.text.len() + 1;
            base
        })
        .collect();
    let total = next.saturating_sub(1);
    let last = diff.lines.iter().filter_map(|line| line.number).max();
    let digits = last.map(|last| last.to_string().len());
    let muted = theme::color(cx, "mutedForeground");

    // Only the parts near the visible stretch are built: a frame draws every box again.
    let rem = kept.rem.get();
    let from = -kept.scroll.offset().y - dp(MARGIN).to_pixels(rem);
    let height = kept
        .scroll
        .bounds()
        .size
        .height
        .max(dp(384.).to_pixels(rem));
    let to = from + height + dp(MARGIN * 2.).to_pixels(rem);
    let mut top = px(0.);
    let parts = rows.chunks(PART).enumerate().map(|(index, part)| {
        let measured = kept.heights.borrow().get(&index).copied();
        let tall = measured.unwrap_or_else(|| dp(LINE_HEIGHT * part.len() as f32).to_pixels(rem));
        let near = top + tall >= from && top <= to;
        top += tall;
        if !near {
            return div().h(tall).flex_none().into_any_element();
        }
        let measure = kept.clone();
        div()
            .flex_none()
            .flex()
            .flex_col()
            .min_w_full()
            .when(!wrap, |d| d.items_start())
            .children(part.iter().map(|row| match *row {
                DiffRow::Line(at) => {
                    let line = &diff.lines[at];
                    diff_row(
                        line,
                        (bases[at], total),
                        digits,
                        language,
                        wrap,
                        model,
                        &select,
                        cx,
                    )
                }
                DiffRow::Fold { start, count } => {
                    let label = model
                        .read(cx)
                        .store
                        .trv("diff.showHidden", &[("n", &count.to_string())]);
                    let opened = kept.clone();
                    div()
                        .id(ElementId::Name(format!("fold:{key}:{start}").into()))
                        .role(Role::Button)
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(dp(6.))
                        .px(dp(6.))
                        .py(dp(2.))
                        .cursor_pointer()
                        .bg(theme::color(cx, "muted").opacity(0.6))
                        .text_color(muted)
                        .hover(|s| s.text_color(theme::color(cx, "foreground")))
                        .child(widgets::icon("chevrons-up-down", 12., muted))
                        .child(label)
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            opened.opened.borrow_mut().insert(start);
                            opened.heights.borrow_mut().clear();
                            window.refresh();
                        })
                        .into_any_element()
                }
            }))
            .on_prepaint(move |bounds, window, _| {
                let tall = bounds.size.height;
                measure.rem.set(window.rem_size());
                let old = measure.heights.borrow_mut().insert(index, tall);
                if old.is_some_and(|old| old != tall) || old.is_none() && wrap {
                    window.request_animation_frame();
                }
            })
            .into_any_element()
    });
    let body = mono_text(cx)
        .flex()
        .flex_col()
        .when(!wrap, |d| {
            d.items_start().child(
                div()
                    .h_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .pl(dp(48.))
                    .pr(dp(16.))
                    .child(diff.longest.clone()),
            )
        })
        .py(dp(4.))
        .children(parts);
    scroll_box(format!("diff:{key}"), 384.)
        .track_scroll(&kept.scroll)
        .when(!wrap, |d| d.overflow_x_scroll())
        .child(body)
        .into_any_element()
}

/// One line of a diff; `place` is where its text starts in the block's, and how long that is.
#[allow(clippy::too_many_arguments)]
fn diff_row(
    line: &DiffLine,
    place: (usize, usize),
    digits: Option<usize>,
    language: Option<&'static str>,
    wrap: bool,
    model: &Entity<Model>,
    select: &Option<Slot>,
    cx: &App,
) -> AnyElement {
    let muted = theme::color(cx, "mutedForeground");
    let (mark, background, color) = match line.kind {
        LineKind::Add => (
            "+",
            Some(theme::color(cx, "diffAddition")),
            theme::color(cx, "diffAdditionForeground"),
        ),
        LineKind::Del => (
            "−",
            Some(theme::color(cx, "diffDeletion")),
            theme::color(cx, "diffDeletionForeground"),
        ),
        LineKind::Context | LineKind::Ending => ("", None, muted.opacity(0.5)),
        LineKind::Hunk => ("", Some(theme::color(cx, "info").opacity(0.06)), muted),
    };
    let hunk = line.kind == LineKind::Hunk;
    let ending = line.kind == LineKind::Ending;
    let text = if ending {
        model.read(cx).store.tr("diff.noEnding").to_owned()
    } else if line.text.is_empty() {
        " ".to_owned()
    } else {
        line.text.clone()
    };
    let highlights = language
        .filter(|_| !hunk && !ending && text.len() <= HIGHLIGHT_LIMIT)
        .map(|language| styles(language, &text, 0, cx))
        .unwrap_or_default();
    div()
        .flex()
        .min_w_full()
        .when_some(background, |d, background| d.bg(background))
        .when(ending, |d| d.text_color(muted))
        .when(hunk, |d| {
            d.my(dp(2.)).text_color(theme::color(cx, "infoForeground"))
        })
        .when_some(digits, |d, digits| {
            d.child(
                div()
                    .w(dp(7.5 * digits as f32 + 8.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .text_color(muted.opacity(0.6))
                    .children(line.number.map(|number| number.to_string())),
            )
        })
        .child(
            div()
                .w(dp(24.))
                .flex_none()
                .flex()
                .justify_center()
                .text_color(color)
                .child(mark),
        )
        .child(
            div()
                .pr(dp(16.))
                .map(|d| {
                    if wrap {
                        d.flex_1().min_w_0()
                    } else {
                        d.whitespace_nowrap()
                    }
                })
                .child(match select {
                    Some(slot) if !ending => slot
                        .run(place.0, line.text.len(), place.1, text.into(), highlights)
                        .0
                        .into_any_element(),
                    _ => StyledText::new(text)
                        .with_highlights(highlights)
                        .into_any_element(),
                }),
        )
        .into_any_element()
}

/// A block that pulses after the output of a running command.
fn running_cursor(cx: &App) -> impl IntoElement {
    div()
        .w(dp(6.))
        .h(dp(12.))
        .bg(theme::color(cx, "mutedForeground").opacity(0.6))
        .with_animation(
            "terminal-cursor",
            Animation::new(Duration::from_secs(2)).repeat(),
            |cursor, delta| cursor.opacity(0.5 + (delta - 0.5).abs()),
        )
}

/// Printed text as drawn, with its colours in those of the theme.
fn terminal_text(text: &str, cx: &App) -> (String, Vec<(Range<usize>, HighlightStyle)>, bool) {
    let (text, styles, truncated) = terminal::shown(text);
    let highlights = styles
        .into_iter()
        .map(|(range, style)| {
            let color = style.color.map(|color| {
                theme::color(
                    cx,
                    match color {
                        Color::Red => "errorForeground",
                        Color::Green => "successForeground",
                        Color::Yellow => "warningForeground",
                        Color::Blue => "infoForeground",
                        Color::Magenta => "primary",
                        Color::Gray => "mutedForeground",
                    },
                )
            });
            let highlight = HighlightStyle {
                color,
                font_weight: style.bold.then_some(FontWeight::BOLD),
                ..HighlightStyle::default()
            };
            (range, highlight)
        })
        .collect();
    (text, highlights, truncated)
}

#[allow(clippy::too_many_arguments)]
pub fn terminal_block(
    key: &str,
    command: Option<&str>,
    output: &str,
    exit_code: Option<i32>,
    running: bool,
    model: &Entity<Model>,
    select: Option<Slot>,
    mark: Mark,
    cx: &App,
) -> AnyElement {
    let muted = theme::color(cx, "mutedForeground");
    let (text, highlights, truncated) = terminal_text(output, cx);
    let exit = exit_code.map(|code| {
        let label = model
            .read(cx)
            .store
            .trv("item.exitCode", &[("code", &code.to_string())]);
        div()
            .flex_none()
            .text_color(if code == 0 {
                muted
            } else {
                theme::color(cx, "errorForeground")
            })
            .child(label)
    });
    let head = command.map(|command| {
        let command = unwrap_shell(command);
        let marked = mark(&command);
        header(cx)
            .items_start()
            .font_family(super::rows::mono(cx))
            .child(div().text_color(muted).child("$"))
            .child(div().flex_1().min_w_0().child(selectable(
                select.as_ref().map(|slot| Slot {
                    part: format!("{}:command", slot.part),
                    ..slot.clone()
                }),
                command,
                marked,
            )))
            .children(exit)
    });
    let body = (!output.is_empty() || running).then(|| {
        scroll_box(format!("terminal:{key}"), 288.).child(
            mono_text(cx)
                .px(dp(12.))
                .py(dp(8.))
                .when(!text.is_empty(), |d| {
                    d.child(selectable(select.clone(), text, highlights))
                })
                .when(running, |d| d.child(running_cursor(cx)))
                .children(copy_whole(key, || terminal::plain(output), truncated)),
        )
    });
    panel(cx).children(head).children(body).into_any_element()
}

/// Plain output of a tool.
pub fn text_block(key: &str, text: &str, select: Option<Slot>, cx: &App) -> AnyElement {
    let (body, highlights, truncated) = terminal_text(text, cx);
    scroll_box(format!("text:{key}"), 256.)
        .child(
            mono_text(cx)
                .child(selectable(select, body, highlights))
                .children(copy_whole(key, || terminal::plain(text), truncated)),
        )
        .into_any_element()
}

/// The pretty form of `value` as drawn, with its colours; strings stay as they are.
fn json_text(value: &Value, cx: &App) -> (String, Vec<(Range<usize>, HighlightStyle)>, bool) {
    let whole = match value {
        Value::String(text) => text.clone(),
        value => serde_json::to_string_pretty(value).unwrap_or_default(),
    };
    let (text, truncated) = shown(&whole);
    let mut highlights = Vec::new();
    if !value.is_string() && whole.len() <= HIGHLIGHT_LIMIT {
        let mut offset = 0;
        for line in text.split('\n') {
            highlights.extend(styles("json", line, offset, cx));
            offset += line.len() + 1;
        }
    }
    (text, highlights, truncated)
}

pub fn json_block(
    key: &str,
    label: &str,
    value: &Value,
    select: Option<Slot>,
    cx: &App,
) -> AnyElement {
    let (text, highlights, truncated) = json_text(value, cx);
    let head = header(cx)
        .py(dp(4.))
        .justify_between()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::color(cx, "mutedForeground"))
        .child(label.to_uppercase())
        .children(copy_whole(
            key,
            || serde_json::to_string_pretty(value).unwrap_or_default(),
            truncated,
        ));
    let body = scroll_box(format!("json:{key}"), 256.).child(
        mono_text(cx)
            .px(dp(12.))
            .py(dp(8.))
            .child(selectable(select, text, highlights)),
    );
    panel(cx).child(head).child(body).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{grammar, parse};

    #[test]
    fn colours_the_languages_the_web_does() {
        for (lang, line) in [
            ("rs", "let a = \"b\"; // c"),
            ("py", "def f(): return 1"),
            ("toml", "a = 1"),
            ("tsx", "const a = 1"),
            ("yml", "a: true"),
            ("ps1", "$a = 1"),
            ("json", "{\"a\": 1}"),
        ] {
            let grammar = grammar(lang).unwrap();
            assert!(!parse(grammar, line).is_empty(), "{lang}");
        }
        assert_eq!(grammar("cpp"), None);
    }
}

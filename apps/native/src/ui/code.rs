//! Diff, terminal, JSON and plain tool output (`apps/web/src/components/chat/ToolDetails.tsx`),
//! with syntax colours from the grammars the Markdown view uses.

use std::{
    borrow::Cow,
    cell::RefCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    rc::Rc,
    sync::LazyLock,
    time::Duration,
};

use super::timeline_select::Slot;
use gpui_kit::component::{ActiveTheme as _, button::Button, clipboard::Clipboard};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxSet};
use verre_client::selection::{SHOWN_LINES, shown};
use verre_client::{
    format::{relative_to_cwd, reveal_hidden},
    timeline::{DiffLine, LineKind, diff_lines, unwrap_shell},
};
use verre_proto::{ToolContent, rpc::OpenTarget};

use super::widgets::{self, dp};
use crate::{model::Model, theme};

/// Lines drawn in one box; the rest is reached by copying.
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
pub fn open_file_button(
    id: SharedString,
    cwd: Option<String>,
    path: String,
    model: &Entity<Model>,
    cx: &App,
) -> Button {
    let store = &model.read(cx).store;
    let cwd = cwd.filter(|_| !store.app.as_ref().is_some_and(|app| app.remote_client));
    let (icon, label) = if cwd.is_some() {
        ("square-arrow-out-up-right", store.tr("open.editor"))
    } else {
        ("copy", store.tr("open.copyPath"))
    };
    let model = model.clone();
    widgets::icon_button_xs(id, icon, label, cx).on_click(move |_, _, cx| {
        cx.stop_propagation();
        match &cwd {
            Some(cwd) => model.update(cx, |model, cx| {
                model.act(cx, |store| {
                    store.open_external(cwd, OpenTarget::Editor, Some(&path), None)
                })
            }),
            None => super::actions::copy(&model, &path, cx),
        }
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

/// A diff with its file header; `bare` leaves the header to the caller.
pub fn diff_block(
    key: &str,
    content: &ToolContent,
    cwd: Option<&str>,
    model: &Entity<Model>,
    bare: bool,
    select: Option<Slot>,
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
    let diff = diff(content);
    let wrap = model.read(cx).store.ui.code_wrap;
    let muted = theme::color(cx, "mutedForeground");
    let added = theme::color(cx, "diffAdditionForeground");
    let removed = theme::color(cx, "diffDeletionForeground");
    let language = path.rsplit('.').next().and_then(grammar);
    let truncated = diff.lines.len() > SHOWN_LINES;
    let head = (!bare).then(|| {
        let group = SharedString::from(format!("diff-head:{key}"));
        let new_file = old_text.is_none() && unified.as_deref().is_none_or(str::is_empty);
        let relative = reveal_hidden(&relative_to_cwd(path, cwd.unwrap_or_default())).into_owned();
        let new_label = model.read(cx).store.tr("item.newFile");
        header(cx)
            .group(group.clone())
            .items_center()
            .child(
                div().flex_1().min_w_0().child(widgets::with_tooltip(
                    div()
                        .id(ElementId::Name(format!("diff-path:{key}").into()))
                        .truncate()
                        .font_family(super::rows::mono(cx))
                        .child(relative),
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
                        cwd.map(str::to_owned),
                        path.clone(),
                        model,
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
            .children(copy_whole(
                key,
                || {
                    diff.lines
                        .iter()
                        .map(|line| {
                            let mark = match line.kind {
                                LineKind::Add => "+",
                                LineKind::Del => "-",
                                LineKind::Context => " ",
                                LineKind::Hunk => "",
                            };
                            format!("{mark}{}", line.text)
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                },
                truncated,
            ))
    });
    // Each line's place in the block's text, which joins them without the gutter.
    let mut next = 0;
    let lines: Vec<(usize, &DiffLine)> = diff
        .lines
        .iter()
        .take(SHOWN_LINES)
        .map(|line| {
            let base = next;
            next += line.text.len() + 1;
            (base, line)
        })
        .collect();
    let total = next.saturating_sub(1);
    let body = mono_text(cx)
        .flex()
        .flex_col()
        .when(!wrap, |d| d.items_start())
        .py(dp(4.))
        .children(lines.into_iter().map(|(base, line)| {
            let (mark, background, color) = match line.kind {
                LineKind::Add => ("+", Some(theme::color(cx, "diffAddition")), added),
                LineKind::Del => ("−", Some(theme::color(cx, "diffDeletion")), removed),
                LineKind::Context => ("", None, muted.opacity(0.5)),
                LineKind::Hunk => ("", Some(theme::color(cx, "info").opacity(0.06)), muted),
            };
            let hunk = line.kind == LineKind::Hunk;
            let text = if line.text.is_empty() {
                " ".to_owned()
            } else {
                line.text.clone()
            };
            let highlights = language
                .filter(|_| !hunk && text.len() <= HIGHLIGHT_LIMIT)
                .map(|language| styles(language, &text, 0, cx))
                .unwrap_or_default();
            div()
                .flex()
                .min_w_full()
                .when_some(background, |d, background| d.bg(background))
                .when(hunk, |d| {
                    d.my(dp(2.)).text_color(theme::color(cx, "infoForeground"))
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
                        .child(match &select {
                            Some(slot) => slot
                                .run(base, line.text.len(), total, text.into(), highlights)
                                .0
                                .into_any_element(),
                            None => StyledText::new(text)
                                .with_highlights(highlights)
                                .into_any_element(),
                        }),
                )
        }));
    let body = scroll_box(format!("diff:{key}"), 384.)
        .when(!wrap, |d| d.overflow_x_scroll())
        .child(body);
    if bare {
        return div().min_w_0().child(body).into_any_element();
    }
    panel(cx).children(head).child(body).into_any_element()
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

#[allow(clippy::too_many_arguments)]
pub fn terminal_block(
    key: &str,
    command: Option<&str>,
    output: &str,
    exit_code: Option<i32>,
    running: bool,
    model: &Entity<Model>,
    select: Option<Slot>,
    cx: &App,
) -> AnyElement {
    let muted = theme::color(cx, "mutedForeground");
    let (text, truncated) = shown(output);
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
        header(cx)
            .items_start()
            .font_family(super::rows::mono(cx))
            .child(div().text_color(muted).child("$"))
            .child(div().flex_1().min_w_0().child(selectable(
                select.as_ref().map(|slot| Slot {
                    part: format!("{}:command", slot.part),
                    ..slot.clone()
                }),
                unwrap_shell(command),
                Vec::new(),
            )))
            .children(exit)
    });
    let body = (!output.is_empty() || running).then(|| {
        scroll_box(format!("terminal:{key}"), 288.).child(
            mono_text(cx)
                .px(dp(12.))
                .py(dp(8.))
                .when(!text.is_empty(), |d| {
                    d.child(selectable(select.clone(), text, Vec::new()))
                })
                .when(running, |d| d.child(running_cursor(cx)))
                .children(copy_whole(key, || output.to_owned(), truncated)),
        )
    });
    panel(cx).children(head).children(body).into_any_element()
}

/// Plain output of a tool, as written.
pub fn text_block(key: &str, text: &str, select: Option<Slot>, cx: &App) -> AnyElement {
    let (body, truncated) = shown(text);
    scroll_box(format!("text:{key}"), 256.)
        .child(
            mono_text(cx)
                .child(selectable(select, body, Vec::new()))
                .children(copy_whole(key, || text.to_owned(), truncated)),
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

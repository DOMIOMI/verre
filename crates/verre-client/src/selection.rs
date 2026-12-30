//! The conversation's own text selection. The list draws only the rows in view, so positions
//! name an item and an offset into its text, and a copy is built from the items themselves,
//! laid out as a browser copies the web app's page.

use std::ops::Range;

use markdown::mdast::Node;
use verre_proto::{ContentBlock, Item, ItemKind, ToolCall, ToolContent, ToolStatus};

use crate::{
    markdown::{display, Files, VISUALIZATION},
    math,
    outline::{self, Tag},
    terminal,
    timeline::{self, Segment},
};

/// Lines of a tool's output or JSON that are drawn, and so can be selected.
pub const SHOWN_LINES: usize = 1000;

/// The first lines of `text` that are drawn, and whether some are not.
pub fn shown(text: &str) -> (String, bool) {
    let mut lines = text.lines();
    let shown = lines
        .by_ref()
        .take(SHOWN_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    (shown, lines.next().is_some())
}

/// Names one run of selectable text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Key {
    /// The timeline item whose row holds it.
    pub top: String,
    /// The item drawn: `top`, or a step inside it.
    pub item: String,
    /// Which of the item's texts.
    pub part: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plain,
    /// Offsets index the Markdown source as shown.
    Markdown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub key: Key,
    pub kind: Kind,
    /// Text of an agent message, which is what can be quoted.
    pub answer: bool,
    /// Empty when only the order was asked for.
    pub text: String,
}

/// The rows of a conversation as they would be drawn.
pub trait Document {
    fn rows(&self) -> usize;
    /// The row drawing the timeline item `top`.
    fn row_of(&self, top: &str) -> Option<usize>;
    /// The selectable text of one row in reading order, with the text itself when asked.
    fn blocks(&self, row: usize, text: bool) -> Vec<Block>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Point {
    pub key: Key,
    pub offset: usize,
}

/// What one drag step takes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Char,
    Word,
    Paragraph,
}

/// A place in reading order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub row: usize,
    pub block: usize,
    pub offset: usize,
}

/// The selection in reading order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: Place,
    pub end: Place,
}

impl Span {
    /// The selected bytes of block `block` of `row`, which holds `len` bytes.
    pub fn range(&self, row: usize, block: usize, len: usize) -> Option<Range<usize>> {
        let at = (row, block);
        let (start, end) = (
            (self.start.row, self.start.block),
            (self.end.row, self.end.block),
        );
        if at < start || at > end {
            return None;
        }
        let from = if at == start { self.start.offset } else { 0 };
        let to = if at == end { self.end.offset } else { len };
        let (from, to) = (from.min(len), to.min(len));
        (from < to).then_some(from..to)
    }

    /// Whether every block of `row` is selected whole.
    pub fn covers(&self, row: usize) -> bool {
        self.start.row < row && row < self.end.row
    }

    pub fn is_empty(&self) -> bool {
        self.start >= self.end
    }
}

/// The unit first taken and the unit under the pointer; what lies between is selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    anchor: (Point, Point),
    head: (Point, Point),
    pub unit: Unit,
}

impl Selection {
    pub fn new(from: Point, to: Point, unit: Unit) -> Self {
        Self {
            anchor: (from.clone(), to.clone()),
            head: (from, to),
            unit,
        }
    }

    /// Moves the free end; the anchor stays.
    pub fn extend(&mut self, from: Point, to: Point) {
        self.head = (from, to);
    }

    /// Everything from the first selectable text to the last.
    pub fn all(document: &impl Document) -> Option<Self> {
        let first =
            (0..document.rows()).find_map(|row| document.blocks(row, false).into_iter().next())?;
        let last = (0..document.rows())
            .rev()
            .find_map(|row| document.blocks(row, true).pop())?;
        let end = last.text.len();
        Some(Self::new(
            Point {
                key: first.key,
                offset: 0,
            },
            Point {
                key: last.key,
                offset: end,
            },
            Unit::Char,
        ))
    }

    /// The selection in reading order; `None` once an item it ends in is gone. An end whose
    /// text is folded away falls back to the start of its row.
    pub fn span(&self, document: &impl Document) -> Option<Span> {
        let place = |point: &Point| {
            let row = document.row_of(&point.key.top)?;
            let found = document
                .blocks(row, false)
                .iter()
                .position(|block| block.key == point.key);
            Some(Place {
                row,
                block: found.unwrap_or(0),
                offset: found.map_or(0, |_| point.offset),
            })
        };
        let start = place(&self.anchor.0)?.min(place(&self.head.0)?);
        let end = place(&self.anchor.1)?.max(place(&self.head.1)?);
        Some(Span { start, end })
    }
}

/// What a copy puts on the clipboard.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Copied {
    pub text: String,
    pub html: String,
    /// Whether any of it is an agent's answer.
    pub answer: bool,
}

/// The selected text in reading order, each block on a line of its own.
pub fn copy(document: &impl Document, span: &Span) -> Copied {
    let mut copied = Copied::default();
    let last = span.end.row.min(document.rows().saturating_sub(1));
    for row in span.start.row..=last {
        for (at, block) in document.blocks(row, true).into_iter().enumerate() {
            let Some(range) = span.range(row, at, block.text.len()) else {
                continue;
            };
            let range = floor(&block.text, range.start)..floor(&block.text, range.end);
            let (text, html) = match block.kind {
                Kind::Plain => {
                    let text = block.text[range].to_owned();
                    let html = format!(
                        "<div style=\"white-space:pre-wrap\">{}</div>",
                        escape(&text)
                    );
                    (text, html)
                }
                Kind::Markdown => markdown_fragment(&block.text, range),
            };
            if text.is_empty() {
                continue;
            }
            if !copied.text.is_empty() {
                copied.text.push('\n');
            }
            copied.text.push_str(&text);
            copied.html.push_str(&html);
            copied.answer |= block.answer;
        }
    }
    copied
}

fn floor(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn span_of(node: &Node) -> Option<Range<usize>> {
    node.position()
        .map(|position| position.start.offset..position.end.offset)
}

/// Plain text and HTML of the part of `source` in `range`, as a browser would copy it from the
/// rendered page: a blank line after a paragraph or heading, a line per list item, table row
/// and code line, tabs between cells, no list markers, and math as its source.
pub fn markdown_fragment(source: &str, range: Range<usize>) -> (String, String) {
    let Some(tree) = outline::parse(source) else {
        let text = source[range].to_owned();
        let html = escape(&text);
        return (text, html);
    };
    let mut out = Writer {
        source,
        range,
        text: String::new(),
        breaks: 0,
    };
    let html = out.node(&tree, false);
    (out.text, html)
}

struct Writer<'a> {
    source: &'a str,
    range: Range<usize>,
    text: String,
    /// Line breaks owed before the next text.
    breaks: usize,
}

impl Writer<'_> {
    fn emit(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if !self.text.is_empty() {
            for _ in 0..self.breaks {
                self.text.push('\n');
            }
        }
        self.breaks = 0;
        self.text.push_str(text);
    }

    /// Text on lines of its own, taken whole.
    fn block(&mut self, raw: &str) -> String {
        self.breaks = self.breaks.max(1);
        self.emit(raw);
        self.breaks = self.breaks.max(1);
        if raw.is_empty() {
            String::new()
        } else {
            format!("<div style=\"white-space:pre-wrap\">{}</div>", escape(raw))
        }
    }

    fn touches(&self, span: &Range<usize>) -> bool {
        span.start < self.range.end && span.end > self.range.start
    }

    /// Emits the selected characters of `value`, which `source[span]` renders.
    fn value(&mut self, span: Range<usize>, value: &str) -> String {
        let taken = sliced(self.source, span, value, &self.range);
        self.emit(&taken);
        escape(&taken)
    }

    fn children(&mut self, node: &Node, tight: bool) -> String {
        node.children()
            .into_iter()
            .flatten()
            .map(|child| self.node(child, tight))
            .collect()
    }

    /// Writes the node's text and returns its HTML; empty when nothing of it is selected.
    fn node(&mut self, node: &Node, tight: bool) -> String {
        let Some(span) = span_of(node) else {
            return self.children(node, tight);
        };
        if !matches!(node, Node::Root(_)) && !self.touches(&span) {
            return String::new();
        }
        let wrap = |tag: &str, inner: String| {
            if inner.is_empty() {
                inner
            } else {
                format!("<{tag}>{inner}</{tag}>")
            }
        };
        match node {
            Node::Text(text) => self.value(span, &text.value.replace('\n', " ")),
            Node::Html(html) => match outline::kept_tag(&html.value) {
                Some(Tag::Break) => {
                    self.emit("\n");
                    "<br>".into()
                }
                Some(Tag::Open(tag)) => format!("<{tag}>"),
                Some(Tag::Close(tag)) => format!("</{tag}>"),
                None => self.value(span, &html.value),
            },
            Node::InlineCode(code) if outline::list_mark(&code.value).is_some() => String::new(),
            Node::InlineCode(code) => {
                let inner = &self.source[span.clone()];
                let ticks = inner.len() - inner.trim_start_matches('`').len();
                let inner = self.value(span.start + ticks..span.end, &code.value);
                wrap("code", inner)
            }
            // A wrapped formula's value is what was typed.
            Node::InlineMath(node) => {
                let raw = match math::delimited(&node.value) {
                    Some(_) => node.value.trim().to_owned(),
                    None => self.source[span].to_owned(),
                };
                self.emit(&raw);
                escape(&raw)
            }
            Node::Math(node) => {
                let raw = match math::delimited(&node.value) {
                    Some(_) => node.value.trim().to_owned(),
                    None => self.source[span].to_owned(),
                };
                self.block(&raw)
            }
            // A drawn formula is copied as its whole fence, a chart block as its file.
            Node::Code(code)
                if code.lang.as_deref().is_some_and(math::is_math_lang)
                    && math::is_closed_fence(&self.source[span.clone()]) =>
            {
                let raw = self.source[span].to_owned();
                self.block(&raw)
            }
            Node::Code(code) if code.lang.as_deref() == Some(VISUALIZATION) => {
                let path = serde_json::from_str::<serde_json::Value>(&code.value)
                    .ok()
                    .and_then(|data| data["path"].as_str().map(str::to_owned));
                self.block(&path.unwrap_or_default())
            }
            Node::Break(_) => {
                self.emit("\n");
                "<br>".into()
            }
            Node::Emphasis(_) => {
                let inner = self.children(node, tight);
                wrap("em", inner)
            }
            Node::Strong(_) => {
                let inner = self.children(node, tight);
                wrap("strong", inner)
            }
            Node::Delete(_) => {
                let inner = self.children(node, tight);
                wrap("del", inner)
            }
            Node::Link(link) => {
                let inner = self.children(node, tight);
                let web = ["http://", "https://", "mailto:"]
                    .iter()
                    .any(|scheme| link.url.starts_with(scheme));
                if web && !inner.is_empty() {
                    format!("<a href=\"{}\">{inner}</a>", escape(&link.url))
                } else {
                    inner
                }
            }
            Node::Image(_) | Node::ImageReference(_) | Node::Definition(_) => String::new(),
            Node::Paragraph(_) => {
                let inner = self.children(node, tight);
                self.breaks = self.breaks.max(if tight { 1 } else { 2 });
                wrap("p", inner)
            }
            Node::Heading(heading) => {
                let inner = self.children(node, tight);
                self.breaks = self.breaks.max(2);
                wrap(&format!("h{}", heading.depth), inner)
            }
            Node::Code(code) => {
                let fenced = self.source[span.clone()].starts_with(['`', '~']);
                let mut body = span.clone();
                if fenced {
                    let block = &self.source[span];
                    body.start += block.find('\n').map_or(block.len(), |at| at + 1);
                    let last = block.rfind('\n').map_or(0, |at| at + 1);
                    let fence = block[last..].trim_start_matches([' ', '>']);
                    if fence.starts_with("```") || fence.starts_with("~~~") {
                        body.end = span_of(node).map_or(body.end, |s| s.start + last);
                    }
                    body.start = body.start.min(body.end);
                }
                self.breaks = self.breaks.max(1);
                let inner = self.value(body, &code.value);
                self.breaks = self.breaks.max(1);
                wrap("pre", wrap("code", inner))
            }
            Node::List(list) => {
                let spread = list.spread
                    || list.children.iter().any(|item| {
                        matches!(item, Node::ListItem(item) if item.spread
                                && !item.children.iter().any(outline::starts_at_zero))
                    });
                self.breaks = self.breaks.max(1);
                let inner = self.children(node, !spread);
                self.breaks = self.breaks.max(1);
                wrap(if list.ordered { "ol" } else { "ul" }, inner)
            }
            Node::ListItem(_) => {
                self.breaks = self.breaks.max(1);
                let inner = self.children(node, tight);
                wrap("li", inner)
            }
            Node::Blockquote(_) => {
                // The line naming an alert is drawn as its title.
                if let Some((_, text)) = outline::alert(node) {
                    self.range.start = self.range.start.max(text);
                }
                let inner = self.children(node, false);
                wrap("blockquote", inner)
            }
            Node::Table(_) => {
                self.breaks = self.breaks.max(1);
                let inner = self.children(node, tight);
                self.breaks = self.breaks.max(1);
                wrap("table", inner)
            }
            Node::TableRow(row) => {
                self.breaks = self.breaks.max(1);
                let mut inner = String::new();
                let mut any = false;
                for cell in &row.children {
                    if !span_of(cell).is_some_and(|span| self.touches(&span)) {
                        continue;
                    }
                    if any {
                        self.breaks = 0;
                        self.text.push('\t');
                    }
                    any = true;
                    inner.push_str(&format!("<td>{}</td>", self.children(cell, tight)));
                }
                wrap("tr", inner)
            }
            _ => self.children(node, tight),
        }
    }
}

/// The characters of `value` rendered from the bytes of `range`, walking the source along the
/// value so that escapes, entities and line prefixes are passed over.
fn sliced(source: &str, span: Range<usize>, value: &str, range: &Range<usize>) -> String {
    if range.start <= span.start && range.end >= span.end {
        return value.to_owned();
    }
    let mut at = span.start;
    let mut out = String::new();
    let mut rest = value.chars();
    loop {
        let left = rest.as_str();
        let Some(ch) = rest.next() else {
            break;
        };
        let from = &source[at..span.end];
        let entity = from
            .strip_prefix('&')
            .and_then(|tail| tail.find(';'))
            .filter(|&end| end > 0 && end <= 32)
            .map(|end| end + 2)
            .filter(|&len| {
                from.as_bytes()[1..len - 1]
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || *b == b'#')
                    && !left.starts_with(&from[..len])
            });
        let position = match entity {
            Some(len) => {
                at += len;
                at - len
            }
            None => match from.find(ch) {
                Some(found) => {
                    at += found + ch.len_utf8();
                    at - ch.len_utf8()
                }
                None => at,
            },
        };
        if range.contains(&position) {
            out.push(ch);
        }
    }
    out
}

#[derive(PartialEq)]
enum Class {
    Space,
    Word,
    Ideograph,
    Other,
}

fn class(ch: char) -> Class {
    match ch {
        '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' => {
            Class::Ideograph
        }
        ch if ch.is_whitespace() => Class::Space,
        ch if ch.is_alphanumeric() || ch == '_' => Class::Word,
        _ => Class::Other,
    }
}

/// The word a double click at `offset` takes: a run of letters or of spaces, or one mark.
pub fn word_at(text: &str, offset: usize) -> Range<usize> {
    let offset = floor(text, offset);
    let after = text[offset..].chars().next();
    let before = text[..offset].chars().next_back();
    // The caret after a word's last letter still means the word.
    let (at, ch) = match (after, before) {
        (Some(a), Some(b))
            if matches!(class(a), Class::Space | Class::Other)
                && matches!(class(b), Class::Word | Class::Ideograph) =>
        {
            (offset - b.len_utf8(), b)
        }
        (Some(a), _) => (offset, a),
        (None, Some(b)) => (offset - b.len_utf8(), b),
        (None, None) => return 0..0,
    };
    let class_of = class(ch);
    if class_of == Class::Other || ch == '\n' {
        return at..at + ch.len_utf8();
    }
    let same = |c: char| c != '\n' && class(c) == class_of;
    let start = text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| same(*c))
        .last()
        .map_or(at, |(i, _)| i);
    let end = text[at..]
        .char_indices()
        .find(|(_, c)| !same(*c))
        .map_or(text.len(), |(i, _)| at + i);
    start..end
}

fn line_at(text: &str, offset: usize) -> Range<usize> {
    let offset = floor(text, offset);
    let start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
    let end = text[offset..]
        .find('\n')
        .map_or(text.len(), |at| offset + at);
    start..end
}

/// What a triple click at `offset` takes: the paragraph, heading or cell, and a line of code or
/// plain text.
pub fn paragraph_at(kind: Kind, text: &str, offset: usize) -> Range<usize> {
    fn find(node: &Node, offset: usize) -> Option<Range<usize>> {
        let span = span_of(node)?;
        if offset < span.start || offset > span.end {
            return None;
        }
        match node {
            Node::Paragraph(_) | Node::Heading(_) | Node::TableCell(_) => Some(span),
            _ => node
                .children()
                .into_iter()
                .flatten()
                .find_map(|child| find(child, offset)),
        }
    }
    match kind {
        Kind::Markdown => outline::parse(text)
            .and_then(|tree| find(&tree, offset))
            .unwrap_or_else(|| line_at(text, offset)),
        Kind::Plain => line_at(text, offset),
    }
}

/// The lines of a diff, without the gutter. Those folded away count too.
pub fn diff_text(content: &ToolContent) -> String {
    timeline::diff_lines(content)
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Walks a row the way the timeline draws it. Row labels, buttons, times and turn footers are
/// chrome and left out, as are folded groups and details.
pub struct Reader<'a> {
    pub expanded: &'a dyn Fn(&str) -> bool,
    pub files: Files,
    pub text: bool,
    pub out: Vec<Block>,
}

impl Reader<'_> {
    pub fn segment(&mut self, items: &[Item], segment: &Segment) {
        match segment {
            Segment::Item { at, .. } => {
                if let Some(item) = items.get(*at) {
                    self.item(&item.id, item);
                }
            }
            Segment::Steps {
                items: steps,
                limit,
            } => {
                let earlier = timeline::earlier_steps(steps.len(), *limit);
                let all = steps
                    .first()
                    .and_then(|&at| items.get(at))
                    .is_some_and(|first| (self.expanded)(&timeline::earlier_key(&first.id)));
                for &at in &steps[if all { 0 } else { earlier }..] {
                    if let Some(step) = items.get(at) {
                        self.item(&step.id, step);
                    }
                }
            }
            // The line itself is chrome; an open fold lists its items in rows of their own.
            Segment::Fold { .. } => {}
        }
    }

    fn push(
        &mut self,
        top: &str,
        item: &str,
        part: String,
        kind: Kind,
        text: impl FnOnce() -> String,
    ) {
        self.out.push(Block {
            key: Key {
                top: top.to_owned(),
                item: item.to_owned(),
                part,
            },
            kind,
            answer: false,
            text: if self.text { text() } else { String::new() },
        });
    }

    fn item(&mut self, top: &str, item: &Item) {
        let id = item.id.as_str();
        match &item.kind {
            ItemKind::UserMessage { content } => {
                let texts = || {
                    content.iter().filter_map(|block| match block {
                        ContentBlock::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                };
                if texts().any(|text| !text.is_empty()) {
                    self.push(top, id, String::new(), Kind::Plain, || {
                        texts().collect::<Vec<_>>().join("\n")
                    });
                }
            }
            ItemKind::AgentMessage { text, .. } if !text.is_empty() => {
                let files = self.files;
                self.push(top, id, String::new(), Kind::Markdown, || {
                    display(text, true, files)
                });
                if let Some(block) = self.out.last_mut() {
                    block.answer = true;
                }
            }
            ItemKind::Reasoning { text, streaming }
                if timeline::thought_open(id, *streaming, self.expanded) =>
            {
                let files = self.files;
                self.push(top, id, "thought".into(), Kind::Markdown, || {
                    display(text, false, files)
                });
            }
            ItemKind::ToolCall(call) if (self.expanded)(id) => self.tool(top, item, call),
            ItemKind::Plan { entries } => {
                for (at, entry) in entries.iter().enumerate() {
                    self.push(top, id, format!("plan:{at}"), Kind::Plain, || {
                        entry.content.clone()
                    });
                }
            }
            _ => {}
        }
    }

    fn tool(&mut self, top: &str, item: &Item, call: &ToolCall) {
        if timeline::omitted(call) && !timeline::has_body(call) {
            return;
        }
        let id = item.id.as_str();
        let nested = timeline::subagent_items(call, item.ordinal).filter(|steps| !steps.is_empty());
        for step in nested.iter().flatten() {
            self.item(top, step);
        }
        if nested.is_none() || call.status == ToolStatus::Failed {
            for (at, content) in timeline::body(call).iter().enumerate() {
                match content {
                    ToolContent::Text { text } => {
                        self.push(top, id, format!("c{at}"), Kind::Plain, || {
                            terminal::shown(text).0
                        });
                    }
                    ToolContent::Diff { .. } => {
                        self.push(top, id, format!("c{at}"), Kind::Plain, || {
                            diff_text(content)
                        });
                    }
                    ToolContent::Terminal {
                        command, output, ..
                    } => {
                        if let Some(command) = command {
                            self.push(top, id, format!("c{at}:command"), Kind::Plain, || {
                                timeline::unwrap_shell(command)
                            });
                        }
                        if !output.is_empty() {
                            self.push(top, id, format!("c{at}"), Kind::Plain, || {
                                terminal::shown(output).0
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        if (self.expanded)(&format!("raw:{id}")) {
            for (part, value) in [("in", &call.input), ("out", &call.output)] {
                if let Some(value) = value {
                    self.push(
                        top,
                        id,
                        format!("raw:{part}"),
                        Kind::Plain,
                        || match value {
                            serde_json::Value::String(text) => shown(text).0,
                            value => {
                                shown(&serde_json::to_string_pretty(value).unwrap_or_default()).0
                            }
                        },
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rows(Vec<Vec<(&'static str, Kind, &'static str)>>);

    impl Document for Rows {
        fn rows(&self) -> usize {
            self.0.len()
        }

        fn row_of(&self, top: &str) -> Option<usize> {
            self.0
                .iter()
                .position(|row| row.iter().any(|(id, ..)| *id == top))
        }

        fn blocks(&self, row: usize, text: bool) -> Vec<Block> {
            self.0[row]
                .iter()
                .map(|(id, kind, body)| Block {
                    key: key(id),
                    kind: *kind,
                    answer: *kind == Kind::Markdown,
                    text: if text { (*body).into() } else { String::new() },
                })
                .collect()
        }
    }

    fn key(id: &str) -> Key {
        Key {
            top: id.into(),
            item: id.into(),
            part: String::new(),
        }
    }

    fn point(id: &str, offset: usize) -> Point {
        Point {
            key: key(id),
            offset,
        }
    }

    fn rows() -> Rows {
        Rows(vec![
            vec![("u", Kind::Plain, "first question")],
            vec![],
            vec![("a", Kind::Markdown, "one **two**\n\nthree")],
            vec![("v", Kind::Plain, "second")],
        ])
    }

    #[test]
    fn math_and_diagrams_copy_their_sources() {
        let typed = "Euler \\(e^{i\\pi}\\) costs $5.\n\n\\[\n\\sum_{i} a_i\n\\]\n\n$$\nb\n$$\n\n```math\nc_1\n```\n\n```mermaid\ngraph TD\n  A-->B\n```";
        let shown = display(typed, true, Files::Off);
        let (text, _) = markdown_fragment(&shown, 0..shown.len());
        assert_eq!(
            text,
            "Euler \\(e^{i\\pi}\\) costs $5.\n\n\\[\n\\sum_{i} a_i\n\\]\n$$\nb\n$$\n```math\nc_1\n```\ngraph TD\n  A-->B"
        );
        // A drag ending inside a formula takes it whole.
        let end = shown.find("e^").unwrap() + 1;
        assert_eq!(markdown_fragment(&shown, 0..end).0, "Euler \\(e^{i\\pi}\\)");
    }
    #[test]
    fn a_selection_reads_the_same_dragged_either_way() {
        let document = rows();
        let mut down = Selection::new(point("u", 6), point("u", 6), Unit::Char);
        down.extend(point("v", 3), point("v", 3));
        let mut up = Selection::new(point("v", 3), point("v", 3), Unit::Char);
        up.extend(point("u", 6), point("u", 6));
        let span = down.span(&document).unwrap();
        assert_eq!(Some(span), up.span(&document));
        let copied = copy(&document, &span);
        assert_eq!(copied.text, "question\none two\n\nthree\nsec");
        assert!(copied.answer);
        assert!(span.covers(2) && !span.covers(0));
    }

    #[test]
    fn everything_is_selected_and_a_gone_item_ends_it() {
        let mut document = rows();
        let all = Selection::all(&document).unwrap();
        let span = all.span(&document).unwrap();
        assert_eq!(
            copy(&document, &span).text,
            "first question\none two\n\nthree\nsecond"
        );
        document.0.pop();
        assert_eq!(all.span(&document), None);
    }

    #[test]
    fn an_end_folded_away_falls_back_to_its_row() {
        let document = rows();
        let mut gone = Point {
            key: key("a"),
            offset: 9,
        };
        gone.key.part = "thought".into();
        let selection = Selection::new(point("u", 0), gone, Unit::Char);
        assert_eq!(
            copy(&document, &selection.span(&document).unwrap()).text,
            "first question"
        );
    }

    fn fragment(source: &str, from: &str, to: &str) -> String {
        let start = source.find(from).unwrap();
        let end = source.rfind(to).unwrap() + to.len();
        markdown_fragment(source, start..end).0
    }

    #[test]
    fn markdown_copies_as_the_page_does() {
        let source = "# Title\n\nSome **bold** and `co_de`, [a link](https://x.dev) &amp; \\*stars\\*\nwrapped.\n\n- one\n- two\n  - three\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn a() {\n    b\n}\n```\n\n> said\n\nend $x^2$";
        assert_eq!(
            markdown_fragment(source, 0..source.len()).0,
            "Title\n\nSome bold and co_de, a link & *stars* wrapped.\n\none\ntwo\nthree\na\tb\n1\t2\nfn a() {\n    b\n}\nsaid\n\nend $x^2$"
        );
    }

    #[test]
    fn a_part_of_markdown_takes_only_what_is_inside() {
        let source = "Some **bold** text &lt;x&gt;\n\n```rust\nrust = 1\n```\n\n| ab | cd |\n|--|--|\n| ef | gh |";
        assert_eq!(fragment(source, "ld", "te"), "ld te");
        assert_eq!(fragment(source, "text", "&lt;x"), "text <x");
        assert_eq!(fragment(source, "st = ", "1"), "st = 1");
        assert_eq!(fragment(source, "d |", "e"), "d\ne");
        assert_eq!(fragment("> a\n> b", "a", "b"), "a b");
        let list = "- alpha\n\n- beta";
        assert_eq!(fragment(list, "pha", "be"), "pha\n\nbe");
    }

    #[test]
    fn html_keeps_the_structure_and_no_unsafe_link() {
        let (_, html) = markdown_fragment("**a<** [x](javascript:y)\n\n- b", 0..30);
        assert_eq!(
            html,
            "<p><strong>a&lt;</strong> x</p><ul><li><p>b</p></li></ul>"
        );
    }

    #[test]
    fn clicks_take_words_and_paragraphs() {
        let text = "one two_2, 中文句子。\nnext";
        let word = |at: &str, plus: usize| &text[word_at(text, text.find(at).unwrap() + plus)];
        assert_eq!(word("two", 1), "two_2");
        assert_eq!(word(",", 0), "two_2");
        assert_eq!(word("文", 0), "中文句子");
        assert_eq!(word("。", 3), "\n");
        assert_eq!(
            &text[paragraph_at(Kind::Plain, text, text.len() - 2)],
            "next"
        );
        let source = "- one\n- **two** three\n\npara\nmore";
        let range = paragraph_at(Kind::Markdown, source, 10);
        assert_eq!(&source[range], "**two** three");
        let range = paragraph_at(Kind::Markdown, source, source.len() - 1);
        assert_eq!(&source[range], "para\nmore");
    }
}

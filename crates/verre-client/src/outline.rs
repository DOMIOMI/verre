//! The parts of the display source that need the whole text read as Markdown: links to headings,
//! the few HTML tags an agent may write, and list numbers the renderer would not show.

use std::{collections::HashMap, ops::Range};

use markdown::{
    mdast::{ListItem, Node},
    ParseOptions,
};

use crate::markdown::{code_span, percent_decode};

/// Ends every tag kept as HTML, so that no other text turns HTML on.
const KEPT: &str = " data-verre>";
const TAGS: [&str; 10] = [
    "sub", "sup", "kbd", "b", "strong", "i", "em", "s", "del", "u",
];

/// Opens a code span holding a list marker the view draws and no copy takes.
const MARK: &str = "\u{E200}mark\u{E202}";
const MARK_END: char = '\u{E201}';

/// The kinds of GitHub's alerts, `> [!NOTE]`.
pub const ALERTS: [&str; 5] = ["note", "tip", "important", "warning", "caution"];

/// Whether the renderer has to read tags in `shown`: only those [`kept`] wrote are in it.
pub fn has_tags(shown: &str) -> bool {
    shown.contains(KEPT)
}

/// The tree the renderer builds for `source`; the parser panics on a few inputs.
pub(crate) fn parse(source: &str) -> Option<Node> {
    parse_with(source, has_tags(source))
}

pub(crate) fn parse_with(source: &str, html: bool) -> Option<Node> {
    let mut options = ParseOptions::gfm();
    options.constructs.math_flow = true;
    options.constructs.math_text = true;
    options.constructs.html_flow = html;
    options.constructs.html_text = html;
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(source, &options).ok()
    }))
    .ok()
    .flatten()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tag {
    Break,
    Open(&'static str),
    Close(&'static str),
}

/// A `<br>` or one of [`TAGS`] without attributes at the start of `text`, or its end
/// tag, and how long it is.
pub(crate) fn tag(text: &str) -> Option<(usize, Tag)> {
    let inner = text.strip_prefix('<')?;
    let end = inner.find('>').filter(|end| *end <= 7)?;
    let len = end + 2;
    let name = inner[..end].to_ascii_lowercase();
    if name.trim_end_matches('/').trim_end() == "br" {
        return Some((len, Tag::Break));
    }
    let known = |name: &str| TAGS.into_iter().find(|tag| *tag == name);
    match name.strip_prefix('/') {
        Some(name) => known(name).map(|tag| (len, Tag::Close(tag))),
        None => known(&name).map(|tag| (len, Tag::Open(tag))),
    }
}

pub(crate) fn mentions_tag(text: &str) -> bool {
    text.match_indices('<')
        .any(|(at, _)| tag(&text[at..]).is_some())
}

/// The tag as the renderer gets it.
pub(crate) fn kept(tag: Tag) -> String {
    match tag {
        Tag::Break => format!("<br{KEPT}"),
        Tag::Open(name) => format!("<{name}{KEPT}"),
        Tag::Close(name) => format!("</{name}>"),
    }
}

/// The tag of an HTML node of a display source.
pub(crate) fn kept_tag(html: &str) -> Option<Tag> {
    let bare = html.strip_suffix(KEPT).map(|start| format!("{start}>"));
    let (len, tag) = tag(bare.as_deref().unwrap_or(html))?;
    (bare.is_some() == !matches!(tag, Tag::Close(_))
        && len == bare.as_deref().unwrap_or(html).len())
    .then_some(tag)
}

fn walk<'a>(node: &'a Node, visit: &mut impl FnMut(&'a Node)) {
    visit(node);
    for child in node.children().into_iter().flatten() {
        walk(child, visit);
    }
}

/// Whether every piece of HTML in the tree is a tag [`kept`] wrote.
pub(crate) fn only_kept(tree: &Node) -> bool {
    let mut only = true;
    walk(tree, &mut |node| {
        if let Node::Html(html) = node {
            only &= kept_tag(&html.value).is_some();
        }
    });
    only
}

/// The name of the alert a blockquote is, and where the text after its first line starts.
pub(crate) fn alert(quote: &Node) -> Option<(&'static str, usize)> {
    let Node::Blockquote(quote) = quote else {
        return None;
    };
    let Some(Node::Paragraph(paragraph)) = quote.children.first() else {
        return None;
    };
    let Some(Node::Text(text)) = paragraph.children.first() else {
        return None;
    };
    let name = text.value.strip_prefix("[!")?.strip_suffix(']')?;
    let name = ALERTS
        .into_iter()
        .find(|alert| alert.eq_ignore_ascii_case(name))?;
    let last = match paragraph.children.get(1) {
        None => &paragraph.children[0],
        Some(line_break @ Node::Break(_)) => line_break,
        Some(_) => return None,
    };
    Some((name, last.position()?.end.offset))
}

/// The label of a list marker written as a code span's `value`.
pub fn list_mark(value: &str) -> Option<&str> {
    value.strip_prefix(MARK)?.strip_suffix(MARK_END)
}

/// Whether a paragraph holds pictures and no words.
pub fn only_pictures(paragraph: &Node) -> bool {
    let children = paragraph.children().map(Vec::as_slice).unwrap_or_default();
    children.iter().any(|node| matches!(node, Node::Image(_)))
        && children.iter().all(|node| match node {
            Node::Image(_) | Node::Break(_) => true,
            Node::Text(text) => text.value.trim().is_empty(),
            _ => false,
        })
}

fn plain_text(node: &Node, out: &mut String) {
    match node {
        Node::Text(text) => out.push_str(&text.value),
        Node::InlineCode(code) if list_mark(&code.value).is_none() => out.push_str(&code.value),
        Node::InlineMath(math) => out.push_str(&math.value),
        Node::Break(_) => out.push(' '),
        _ => {
            for child in node.children().into_iter().flatten() {
                plain_text(child, out);
            }
        }
    }
}

/// A heading's name in links, as GitHub makes it.
fn slug(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | ' ' | '_') || is_mark(*c))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

/// Combining marks and the joiners of words, which are part of a name without being letters.
fn is_mark(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036f | 0x0483..=0x0489 | 0x0591..=0x05bd | 0x064b..=0x065f | 0x0900..=0x0903
        | 0x093a..=0x094f | 0x0e31..=0x0e4e | 0x203f..=0x2040 | 0x3099..=0x309a | 0xfe0f)
}

/// Every heading's name and where its text starts.
fn headings(tree: &Node) -> HashMap<String, usize> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut places = HashMap::new();
    walk(tree, &mut |node| {
        let Node::Heading(heading) = node else { return };
        let mut text = String::new();
        plain_text(node, &mut text);
        let name = slug(&text);
        let start = heading.children.first().and_then(Node::position);
        let Some(start) = start.or(heading.position.as_ref()) else {
            return;
        };
        let count = seen.entry(name.clone()).or_default();
        *count += 1;
        let name = match *count {
            1 => name,
            count => format!("{name}-{}", count - 1),
        };
        if name.contains('-') {
            seen.entry(name.clone()).or_insert(1);
        }
        places.entry(name).or_insert(start.start.offset);
    });
    places
}

/// A link's address without its percent signs.
fn fragment(url: &str) -> Option<String> {
    Some(percent_decode(url.strip_prefix('#')?).to_lowercase())
}

/// Where the text of the heading that `url`, a `#link`, leads to starts in `shown`.
pub fn heading_offset(shown: &str, url: &str) -> Option<usize> {
    headings(&parse(shown)?).get(&fragment(url)?).copied()
}

struct Edits<'a> {
    source: &'a str,
    edits: Vec<(Range<usize>, String)>,
}

impl Edits<'_> {
    fn insert(&mut self, at: usize, text: String) {
        self.edits.push((at..at, text));
    }

    /// Writes `label` where the item's text starts, for the view to draw as its marker.
    fn mark(&mut self, item: &ListItem, label: &str) {
        let Some(Node::Paragraph(paragraph)) = item.children.first() else {
            return;
        };
        let Some(at) = paragraph.position.as_ref().map(|at| at.start.offset) else {
            return;
        };
        // Ticks right after the span would join its own.
        let apart = if self.source[at..].starts_with('`') {
            "\u{200b}"
        } else {
            ""
        };
        let span = code_span(&format!("{MARK}{label}{MARK_END}"));
        self.insert(at, format!("{span}{apart}"));
    }

    /// The renderer letters a list inside another, except one that starts at zero; an empty
    /// item takes no room, so one in front lets the rest show the numbers they were given.
    fn start_at_zero(&mut self, at: usize) {
        let line = self.source[..at].rfind('\n').map_or(0, |end| end + 1);
        let before = &self.source[line..at];
        let indent: String = before
            .chars()
            .map(|c| {
                if c == '>' || c.is_whitespace() {
                    c
                } else {
                    ' '
                }
            })
            .collect();
        if indent == before {
            // An empty item cannot follow a paragraph without a blank line between them.
            let blank = indent.trim_end();
            self.insert(line, format!("{blank}\n{indent}0.\n"));
        } else {
            self.insert(at, format!("0.\n{indent}"));
        }
    }

    /// Any other first number stands beside a bullet.
    fn number_beside(&mut self, items: &[Node], start: u32) {
        let mut edits = Vec::new();
        for item in items {
            let Some(at) = item.position().map(|at| at.start.offset) else {
                return;
            };
            let rest = &self.source[at..];
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let marker = digits + 1;
            let Some(after) = rest.get(marker..) else {
                return;
            };
            let spaces = after.len() - after.trim_start_matches(' ').len();
            // More room than this would make the text code.
            if digits == 0 || spaces == 0 || digits + spaces > 4 {
                return;
            }
            edits.push((at..at + marker, format!("+{}", " ".repeat(digits))));
        }
        self.edits.extend(edits);
        for (item, number) in items.iter().zip(start..) {
            if let Node::ListItem(item) = item {
                self.mark(item, &format!("{number}."));
            }
        }
    }

    /// `in_task`: directly inside a task, where the renderer shows no markers.
    fn lists(&mut self, node: &Node, depth: usize, in_task: bool) {
        if let Node::List(list) = node {
            let start = list.start.unwrap_or(1);
            if in_task {
                for (item, number) in list.children.iter().zip(start..) {
                    let Node::ListItem(item) = item else { continue };
                    if item.checked.is_none() {
                        let label = if list.ordered {
                            format!("{number}.")
                        } else {
                            "•".to_owned()
                        };
                        self.mark(item, &label);
                    }
                }
            } else if list.ordered && depth > 0 {
                match (start, list.position.as_ref()) {
                    (1, Some(at)) => self.start_at_zero(at.start.offset),
                    (2.., _) => self.number_beside(&list.children, start),
                    _ => {}
                }
            }
        }
        let (depth, in_task) = match node {
            Node::ListItem(item) => (depth + 1, item.checked.is_some()),
            _ => (depth, in_task),
        };
        for child in node.children().into_iter().flatten() {
            self.lists(child, depth, in_task);
        }
    }

    /// Gives pictures on lines of their own a paragraph of their own, where they have the room of
    /// the column rather than of a line.
    fn pictures(&mut self, tree: &Node) {
        walk(tree, &mut |node| {
            let Node::Paragraph(paragraph) = node else {
                return;
            };
            if only_pictures(node) {
                return;
            }
            let lines = paragraph
                .children
                .split(|child| matches!(child, Node::Break(_)));
            let mut before = None;
            for line in lines {
                let pictures = line.iter().any(|node| matches!(node, Node::Image(_)))
                    && line.iter().all(|node| match node {
                        Node::Image(_) => true,
                        Node::Text(text) => text.value.trim().is_empty(),
                        _ => false,
                    });
                let start = line.first().and_then(Node::position);
                let start = start.filter(|_| before.is_some_and(|before| before || pictures));
                if let Some(start) = start {
                    let at = start.start.offset;
                    let line = self.source[..at].rfind('\n').map_or(0, |end| end + 1);
                    let prefix = self.source[line..at].trim_end();
                    self.edits.push((line..line, format!("{prefix}\n")));
                }
                before = Some(pictures);
            }
        });
    }

    /// Links to headings that are not there become plain text.
    fn anchors(&mut self, tree: &Node) {
        let headings = headings(tree);
        walk(tree, &mut |node| {
            let Node::Link(link) = node else { return };
            let known = fragment(&link.url).is_none_or(|name| headings.contains_key(&name));
            let inner = link.children.first().and_then(Node::position);
            let last = link.children.last().and_then(Node::position);
            if let (false, Some(outer), Some(first), Some(last)) =
                (known, &link.position, inner, last)
            {
                self.edits
                    .push((outer.start.offset..first.start.offset, String::new()));
                self.edits
                    .push((last.end.offset..outer.end.offset, String::new()));
            }
        });
    }
}

/// Whether a line may hold a numbered item inside another item, or a list may be inside a task.
fn nests_lists(shown: &str) -> bool {
    let (mut tasks, mut nested) = (false, false);
    for line in shown.lines() {
        let inner = line.trim_start_matches([' ', '\t', '>']);
        let item = inner.trim_start_matches(['-', '*', '+', ' ']);
        tasks |= ["[ ]", "[x]", "[X]"].iter().any(|mark| line.contains(mark));
        nested |= inner.len() < line.len() && inner.starts_with(['-', '*', '+']);
        let digits = item.bytes().take_while(u8::is_ascii_digit).count();
        if (1..=9).contains(&digits)
            && item[digits..].starts_with(['.', ')'])
            && item.len() < line.len()
        {
            return true;
        }
    }
    tasks && nested
}

/// `shown` with what only its structure tells: see the module.
pub(crate) fn finish(shown: String) -> String {
    let (lists, anchors) = (nests_lists(&shown), shown.contains("](#"));
    let pictures = shown.contains("![");
    if !lists && !anchors && !pictures {
        return shown;
    }
    let Some(tree) = parse(&shown) else {
        return shown;
    };
    let mut edits = Edits {
        source: &shown,
        edits: Vec::new(),
    };
    if lists {
        edits.lists(&tree, 0, false);
    }
    if anchors {
        edits.anchors(&tree);
    }
    if pictures {
        edits.pictures(&tree);
    }
    let mut edits = edits.edits;
    edits.sort_by_key(|(range, _)| range.start);
    let mut out = String::with_capacity(shown.len() + 64);
    let mut from = 0;
    for (range, text) in edits {
        if range.start < from {
            continue;
        }
        out.push_str(&shown[from..range.start]);
        out.push_str(&text);
        from = range.end;
    }
    out.push_str(&shown[from..]);
    out
}

/// Whether a list starts with the empty item [`Edits::start_at_zero`] adds.
pub(crate) fn starts_at_zero(node: &Node) -> bool {
    matches!(node, Node::List(list) if list.start == Some(0)
        && list.children.first().is_some_and(|item| item.children().is_none_or(|c| c.is_empty())))
}

/// The block of properties at the start of a document, and the text after it.
pub fn front_matter(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix("---")?;
    let (first, body) = rest.split_once('\n')?;
    if !first.trim().is_empty() {
        return None;
    }
    let mut at = 0;
    for line in body.split_inclusive('\n') {
        if matches!(line.trim_end(), "---" | "...") {
            return Some((body[..at].trim_end(), &body[at + line.len()..]));
        }
        at += line.len();
    }
    None
}

/// The path a relative link in `document` leads to, itself relative to what `document` is.
pub fn beside(document: &str, href: &str) -> String {
    let separator = |c: char| c == '/' || c == '\\';
    let scheme = href.split_once(':').is_some_and(|(scheme, _)| {
        scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    });
    if scheme || href.starts_with(['/', '\\', '#', '~']) {
        return href.to_owned();
    }
    let end = href.find(['?', '#']).unwrap_or(href.len());
    let (path, fragment) = href.split_at(end);
    let mut parts: Vec<&str> = document.split(separator).collect();
    parts.pop();
    for part in path.split(separator) {
        match part {
            "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let line = fragment
        .strip_prefix("#L")
        .is_some_and(|line| line.starts_with(|c: char| c.is_ascii_digit()));
    format!("{}{}", parts.join("/"), if line { fragment } else { "" })
}

/// The file a document's picture at `url` is read from. None on a server other than the document's
/// own: Windows would sign in to it as soon as the path is looked at.
pub fn picture_path(document: &str, url: &str) -> Option<String> {
    fn share(path: &str) -> Option<String> {
        let mut parts = path.split(['/', '\\']);
        if parts.next() != Some("") || parts.next() != Some("") {
            return None;
        }
        let share: Vec<&str> = parts.filter(|part| !part.is_empty()).take(2).collect();
        Some(share.join("/").to_lowercase())
    }
    let path = beside(document, &percent_decode(url));
    share(&path)
        .is_none_or(|named| share(document) == Some(named))
        .then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::{display, Files};

    fn shown(text: &str) -> String {
        display(text, true, Files::Folder)
    }

    #[test]
    fn keeps_only_the_few_harmless_tags() {
        assert_eq!(
            shown("H<sub>2</sub>O <q>x</q> a < b"),
            "H<sub data-verre>2</sub>O \\<q>x\\</q> a < b"
        );
        assert_eq!(
            shown("| a |\n|---|\n| x<br>y<BR/>z |"),
            "| a |  \n|---|  \n| x<br data-verre>y<br data-verre>z |"
        );
        // Without one of them nothing is read as HTML.
        assert_eq!(shown("<q>x</q>"), "<q>x</q>");
        assert_eq!(shown("`<br>`"), "`<br>`");
        assert_eq!(shown("<sub>open"), "\\<sub>open");
        assert_eq!(
            shown("</sub> <kbd class=x>K</kbd>"),
            "\\</sub> \\<kbd class=x>K\\</kbd>"
        );
        assert_eq!(
            shown("<https://x.test> <br>"),
            "<https://x.test> <br data-verre>"
        );
        // HTML that slips through leaves all tags as text.
        assert_eq!(
            shown("a<br>b\n\n1. x\n\n    Vec<String>"),
            "a<br>b  \n\n1. x  \n\n    Vec<String>"
        );
        assert!(!has_tags(&shown("x<br>\n\n1. x\n\n    <i>\n")));
        assert!(only_kept(
            &parse(&shown("<br>\ntext <kbd>K</kbd>")).unwrap()
        ));
    }

    #[test]
    fn links_to_missing_headings_are_text() {
        assert_eq!(
            shown("[a](#one) [b](#two)\n\n# One"),
            "[a](#one) b  \n\n# One"
        );
        let text =
            shown("[x](#故障-排查) [y](#a-b_c-1)\n\n## 故障 排查?\n\n# A `b_c`\n\n# a b_c\n");
        let at = heading_offset(&text, "#%E6%95%85%E9%9A%9C-%E6%8E%92%E6%9F%A5").unwrap();
        assert!(text[at..].starts_with("故障 排查?"));
        let at = heading_offset(&text, "#a-b_c-1").unwrap();
        assert!(text[at..].starts_with("a b_c"));
        assert_eq!(heading_offset(&text, "#nowhere"), None);
        assert_eq!(heading_offset(&text, "a-b_c"), None);
    }

    fn list_starts(source: &str) -> Vec<(Option<u32>, usize)> {
        let mut out = Vec::new();
        walk(&parse(source).unwrap(), &mut |node| {
            if let Node::List(list) = node {
                out.push((list.start, list.children.len()));
            }
        });
        out
    }

    #[test]
    fn numbers_inside_a_list_stay_numbers() {
        for text in [
            "- a\n  1. b\n  2. c\n- d",
            "- a\n\n  1. b\n  2. c\n- d",
            "> - a\n>   1. b\n>   2. c\n> - d",
        ] {
            let out = shown(text);
            assert_eq!(list_starts(&out), [(None, 2), (Some(0), 3)], "{out}");
        }
        assert_eq!(
            list_starts(&shown("- 1. a\n  2. b")),
            [(None, 1), (Some(0), 3)]
        );
        assert_eq!(shown("1. a\n2. b"), "1. a  \n2. b");
        let later = shown("- a\n\n  3. b\n  4. `c`");
        assert_eq!(list_starts(&later), [(None, 1), (None, 2)], "{later}");
        assert!(
            later.contains("4.\u{E201}`\u{200b}[`c`]") || later.contains("4.\u{E201}`\u{200b}`c`")
        );
    }

    #[test]
    fn lists_inside_a_task_carry_their_markers() {
        let out = shown("- [ ] a\n  1. b\n  2. c\n     - d\n- [x] e\n  - f");
        let mut marks = Vec::new();
        walk(&parse(&out).unwrap(), &mut |node| {
            if let Node::InlineCode(code) = node {
                marks.push(list_mark(&code.value).unwrap().to_owned());
            }
        });
        assert_eq!(marks, ["1.", "2.", "•"], "{out}");
    }

    #[test]
    fn reads_properties_and_paths_of_a_document() {
        assert_eq!(
            front_matter("---\na: 1\nb: 2\n---\n# T"),
            Some(("a: 1\nb: 2", "# T"))
        );
        assert_eq!(front_matter("---\na: 1"), None);
        assert_eq!(front_matter("--- x\n---\n"), None);
        assert_eq!(beside("docs/guide.md", "api.md"), "docs/api.md");
        assert_eq!(beside("docs/guide.md", "../README.md#L3"), "README.md#L3");
        assert_eq!(beside("docs/guide.md", "./a/b.md#part"), "docs/a/b.md");
        assert_eq!(beside("guide.md", "../x.md"), "../x.md");
        assert_eq!(beside("/w/docs/a.md", "b.md"), "/w/docs/b.md");
        assert_eq!(beside("a/b.md", "https://x.test/y"), "https://x.test/y");
        assert_eq!(beside("a/b.md", "/etc/x"), "/etc/x");
    }

    #[test]
    fn a_picture_is_never_read_from_another_server() {
        for (document, url) in [
            ("a/b.md", "//evil/share/a.png"),
            ("a/b.md", "%2F%5Cevil/share/a.png"),
            ("b.md", "x/..///evil/share/a.png"),
            ("C:/w/b.md", "../..///evil/share/a.png"),
            ("//nas/docs/b.md", "//evil/docs/a.png"),
        ] {
            assert_eq!(picture_path(document, url), None, "{document} {url}");
        }
        assert_eq!(
            picture_path("a/b.md", "my%20pic.png").as_deref(),
            Some("a/my pic.png")
        );
        assert_eq!(
            picture_path(r"\\NAS\docs\b.md", "a.png").as_deref(),
            Some("//NAS/docs/a.png")
        );
    }

    #[test]
    fn finds_alerts() {
        let tree = parse(&shown("> [!Warning]\n> text")).unwrap();
        let (name, at) = alert(&tree.children().unwrap()[0]).unwrap();
        assert_eq!(name, "warning");
        assert!(shown("> [!Warning]\n> text")[at..]
            .trim_start()
            .trim_start_matches("> ")
            .starts_with("text"));
        for other in ["> [!NOTE] title", "> [!other]\n> x", "> x"] {
            assert!(alert(&parse(&shown(other)).unwrap().children().unwrap()[0]).is_none());
        }
    }
}

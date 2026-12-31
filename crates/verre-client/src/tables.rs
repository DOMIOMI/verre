//! Copying a Markdown table (`apps/web/src/lib/markdownClipboard.ts`), read from the text the
//! agent wrote rather than from what is drawn.

use markdown::mdast::{AlignKind, Node};

use crate::{
    outline::{self, Tag},
    selection::escape,
    timeline::answer_markdown,
};

#[derive(Debug, Clone, Default)]
struct Cell {
    text: String,
    html: String,
}

/// A table as written, with its cells as text and as HTML; the first row is the header.
#[derive(Debug, Clone)]
pub struct Table {
    source: String,
    rows: Vec<Vec<Cell>>,
    align: Vec<AlignKind>,
}

fn find<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    if matches!(node, Node::Table(_)) {
        out.push(node);
    }
    for child in node.children().into_iter().flatten() {
        find(child, out);
    }
}

fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if !c.is_whitespace() {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

fn write(node: &Node, source: &str, cell: &mut Cell) {
    let mut both = |text: &str| {
        cell.text.push_str(text);
        cell.html.push_str(&escape(text));
    };
    let wrap = match node {
        Node::Text(text) => return both(&collapse(&text.value)),
        Node::InlineMath(_) => {
            let at = node.position().map(|at| at.start.offset..at.end.offset);
            return both(at.map_or("", |at| &source[at]));
        }
        Node::Image(image) => return both(&format!("[{}]", image.alt)),
        Node::Html(html) => {
            return match outline::tag(&html.value).filter(|(len, _)| *len == html.value.len()) {
                Some((_, Tag::Break)) => {
                    cell.text.push('\n');
                    cell.html.push_str("<br>");
                }
                Some(_) => cell.html.push_str(&html.value.to_ascii_lowercase()),
                None => both(&html.value),
            };
        }
        Node::InlineCode(code) => {
            cell.text.push_str(&code.value);
            cell.html
                .push_str(&format!("<code>{}</code>", escape(&code.value)));
            return;
        }
        Node::Strong(_) => Some("strong"),
        Node::Emphasis(_) => Some("em"),
        Node::Delete(_) => Some("del"),
        _ => None,
    };
    let mut inner = Cell::default();
    for child in node.children().into_iter().flatten() {
        write(child, source, &mut inner);
    }
    cell.text.push_str(&inner.text);
    match (node, wrap) {
        (Node::Link(link), _) if !link.url.starts_with('#') => {
            if inner.text != link.url && format!("mailto:{}", inner.text) != link.url {
                cell.text.push_str(&format!(" ({})", link.url));
            }
            cell.html.push_str(&format!(
                "<a href=\"{}\">{}</a>",
                escape(&link.url),
                inner.html
            ));
        }
        (_, Some(tag)) => cell
            .html
            .push_str(&format!("<{tag}>{}</{tag}>", inner.html)),
        _ => cell.html.push_str(&inner.html),
    }
}

/// Lines of the table without the quote or list they stand in.
fn unindented(source: &str, table: &Node) -> String {
    let Some(at) = table.position() else {
        return String::new();
    };
    let text = &source[at.start.offset..at.end.offset];
    if at.start.column == 1 {
        return text.to_owned();
    }
    text.lines()
        .map(|line| line.trim_start_matches([' ', '\t', '>']))
        .collect::<Vec<_>>()
        .join("\n")
}

impl Table {
    /// The table at `start` of `shown`, the display source of `text`.
    pub fn at(text: &str, shown: &str, start: usize) -> Option<Self> {
        let tree = outline::parse(shown)?;
        let mut drawn = Vec::new();
        find(&tree, &mut drawn);
        let index = drawn
            .iter()
            .position(|table| table.position().is_some_and(|at| at.start.offset == start))?;
        let text = answer_markdown(text);
        let tree = outline::parse_with(&text, true)?;
        let mut written = Vec::new();
        find(&tree, &mut written);
        if written.len() != drawn.len() {
            return None;
        }
        Some(Self::new(&text, written[index]))
    }

    /// The first table of `source`.
    pub fn first(source: &str) -> Option<Self> {
        let tree = outline::parse_with(source, true)?;
        let mut tables = Vec::new();
        find(&tree, &mut tables);
        Some(Self::new(source, tables.first()?))
    }

    fn new(source: &str, table: &Node) -> Self {
        let rows = table
            .children()
            .into_iter()
            .flatten()
            .map(|row| {
                row.children()
                    .into_iter()
                    .flatten()
                    .map(|node| {
                        let mut cell = Cell::default();
                        for child in node.children().into_iter().flatten() {
                            write(child, source, &mut cell);
                        }
                        cell.text = cell
                            .text
                            .split('\n')
                            .map(str::trim)
                            .collect::<Vec<_>>()
                            .join("\n");
                        cell
                    })
                    .collect()
            })
            .collect();
        let align = match table {
            Node::Table(table) => table.align.clone(),
            _ => Vec::new(),
        };
        Self {
            source: unindented(source, table),
            rows,
            align,
        }
    }

    pub fn markdown(&self) -> &str {
        &self.source
    }

    pub fn csv(&self) -> String {
        let cell = |cell: &Cell| {
            let value = cell.text.trim();
            let body = value.strip_prefix(['+', '-']).unwrap_or(value);
            let numeric = body.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                && body.bytes().filter(|b| *b == b'.').count() <= 1
                && body.bytes().any(|b| b.is_ascii_digit());
            // Spreadsheets run a cell starting like a formula.
            let value = if value.starts_with(['=', '+', '-', '@']) && !numeric {
                format!("'{value}")
            } else {
                value.to_owned()
            };
            if value.contains(['"', ',', '\n']) {
                format!("\"{}\"", value.replace('"', "\"\""))
            } else {
                value
            }
        };
        self.rows
            .iter()
            .map(|row| row.iter().map(cell).collect::<Vec<_>>().join(","))
            .collect::<Vec<_>>()
            .join("\r\n")
    }

    pub fn html(&self) -> String {
        let row = |cells: &Vec<Cell>, tag: &str| {
            let cells: String = cells
                .iter()
                .enumerate()
                .map(|(at, cell)| {
                    let align = match self.align.get(at) {
                        Some(AlignKind::Left) => " style=\"text-align:left\"",
                        Some(AlignKind::Center) => " style=\"text-align:center\"",
                        Some(AlignKind::Right) => " style=\"text-align:right\"",
                        _ => "",
                    };
                    format!("<{tag}{align}>{}</{tag}>", cell.html.trim())
                })
                .collect();
            format!("<tr>{cells}</tr>")
        };
        let Some((head, body)) = self.rows.split_first() else {
            return "<table></table>".into();
        };
        let body: String = body.iter().map(|cells| row(cells, "td")).collect();
        let body = if body.is_empty() {
            body
        } else {
            format!("<tbody>{body}</tbody>")
        };
        format!("<table><thead>{}</thead>{body}</table>", row(head, "th"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::{display, Files};

    #[test]
    fn copies_the_table_the_agent_wrote() {
        let table = "| Tool | Doc |\n|:--|--:|\n| **pg** `a/b.rs` | [Doku](https://redis.io/docs) |\n| x<br>y, \"z\" | =1+1 |\n| -5 | https://x.test |";
        let text = format!("| a |\n|---|\n| 1 |\n\n{table}\n\nend");
        let shown = display(&text, true, Files::Folder);
        assert!(!shown.contains(table));
        let start = shown.find("| Tool").unwrap();
        let copied = Table::at(&text, &shown, start).unwrap();
        assert_eq!(copied.markdown(), table);
        assert_eq!(
            copied.csv(),
            "Tool,Doc\r\npg a/b.rs,Doku (https://redis.io/docs)\r\n\"x\ny, \"\"z\"\"\",'=1+1\r\n-5,https://x.test"
        );
        let html = copied.html();
        for part in [
            "<th style=\"text-align:left\">Tool</th>",
            "<strong>pg</strong> <code>a/b.rs</code>",
            "<a href=\"https://redis.io/docs\">Doku</a>",
            "x<br>y, &quot;z&quot;",
        ] {
            assert!(html.contains(part), "{part} not in {html}");
        }
        assert!(Table::at(&text, &shown, start + 1).is_none());
        assert_eq!(Table::first(table).unwrap().markdown(), table);
    }

    #[test]
    fn leaves_out_the_quote_around_a_table() {
        let text = "> | a |\n> |---|\n> | <q>1</q> |";
        let copied = Table::first(text).unwrap();
        assert_eq!(copied.markdown(), "| a |\n|---|\n| <q>1</q> |");
        assert_eq!(copied.csv(), "a\r\n<q>1</q>");
    }
}

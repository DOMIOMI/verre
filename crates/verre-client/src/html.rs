//! The HTML agents and READMEs write among Markdown, turned into Markdown of the same meaning
//! (`htmlAsMarkdown` in `apps/web/src/components/chat/math.ts`). What is not listed here stays
//! text, so a reply about a tag still shows it.

use crate::markdown::{attribute, decode_entities, escape_label, Files};

/// The name of the tag starting `text` and its length, for a tag on one line.
fn tag(text: &str) -> Option<(String, &str, usize)> {
    let inner = text.strip_prefix('<')?;
    let end = inner.find(['>', '\n'])?;
    if !inner[end..].starts_with('>') {
        return None;
    }
    let body = &inner[..end];
    let name = body.find(|c: char| !c.is_ascii_alphanumeric() && c != '/');
    let (name, attributes) = body.split_at(name.unwrap_or(end));
    let attributes = attributes.trim_end_matches('/');
    let name = name.trim_end_matches('/').to_ascii_lowercase();
    (!name.is_empty() && !attributes.contains('<')).then_some((name, attributes, end + 2))
}

/// What stands before `</name>`, and how long that is with the end tag.
fn inside<'a>(text: &'a str, name: &str) -> Option<(&'a str, usize)> {
    let end = format!("</{name}>");
    let at = text.to_ascii_lowercase().find(&end)?;
    let inner = &text[..at];
    let whole = !inner.contains("\n\n") && !inner.contains("```");
    whole.then_some((inner, at + end.len()))
}

/// Without the tags in it, on one line.
fn words(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let len = tag(&rest[at..]).map_or(1, |(_, _, len)| len);
        if len == 1 {
            out.push('<');
        }
        rest = &rest[at + len..];
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words of a heading with its pictures and links, on one line.
fn heading(text: &str, files: Files) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let len = match tag(rest) {
            Some((name, _, len)) => match name.as_str() {
                "img" | "a" => markdown(rest, files).map_or(len, |(len, inner)| {
                    out.push_str(&inner);
                    len
                }),
                _ => len,
            },
            None => {
                out.push('<');
                1
            }
        };
        rest = &rest[len..];
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn address(value: &str) -> Option<String> {
    let value = decode_entities(value.trim());
    (!value.is_empty() && !value.contains(['<', '>', '\n'])).then_some(value)
}

/// The Markdown for the HTML starting `text`, and how much of it that takes.
pub(crate) fn markdown(text: &str, files: Files) -> Option<(usize, String)> {
    let document = files == Files::Document;
    if document && text.starts_with("<!--") {
        return Some((text.find("-->")? + 3, String::new()));
    }
    let (name, attributes, len) = tag(text)?;
    let rest = &text[len..];
    let block = |inner: String| Some((len, format!("\n\n{inner}")));
    match name.as_str() {
        "img" => {
            let source = address(attribute(attributes, &["src"])?)?;
            let alt = decode_entities(attribute(attributes, &["alt"]).unwrap_or_default());
            Some((len, format!("![{}](<{source}>)", escape_label(&alt))))
        }
        "a" => {
            let href = address(attribute(attributes, &["href"])?)?;
            let (inner, end) = inside(rest, "a")?;
            let label = match inner.trim() {
                // A picture in a link is named by it.
                picture if picture.starts_with("<img") => {
                    let (_, attributes, _) = tag(picture)?;
                    decode_entities(attribute(attributes, &["alt"]).unwrap_or(&href))
                }
                words_ => words(words_),
            };
            Some((len + end, format!("[{}](<{href}>)", escape_label(&label))))
        }
        "details" => {
            attributes_only(attributes, &["open"]).then_some(())?;
            let after = rest.trim_start().to_ascii_lowercase();
            after.starts_with("<summary").then_some(())?;
            block(String::new())
        }
        "/details"
            if rest
                .lines()
                .next()
                .is_none_or(|line| line.trim().is_empty()) =>
        {
            block(String::new())
        }
        "summary" => {
            let (inner, end) = inside(rest, "summary")?;
            let title = words(inner);
            Some((len + end, format!("\n\n**{title}**\n\n")))
        }
        "p" | "div" | "center" | "/p" | "/div" | "/center" if document => block(String::new()),
        "picture" | "/picture" | "source" | "span" | "/span" if document => {
            Some((len, String::new()))
        }
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if document => {
            let (inner, end) = inside(rest, &name)?;
            let marks = "#".repeat(usize::from(name.as_bytes()[1] - b'0'));
            Some((
                len + end,
                format!("\n\n{marks} {}\n\n", heading(inner, files)),
            ))
        }
        _ => None,
    }
}

fn attributes_only(attributes: &str, known: &[&str]) -> bool {
    attributes
        .split_whitespace()
        .all(|word| known.contains(&word.split('=').next().unwrap_or_default()))
}

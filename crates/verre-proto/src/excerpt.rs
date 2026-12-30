//! Answers cut down to the words a reader needs to recognise them, without their Markdown.

/// Characters of an answer a turn's preview shows.
pub const PREVIEW: usize = 160;

/// The text of a line without its bold marks, code ticks, and the addresses of its links.
fn words(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut at = 0;
    while let Some(c) = line[at..].chars().next() {
        let rest = &line[at..];
        if rest.starts_with("**") || rest.starts_with("~~") {
            at += 2;
        } else if c == '`' {
            at += 1;
        } else if let Some((label, len)) = link(rest) {
            out.push_str(&words(label));
            at += len;
        } else if (c == '*' || c == '_') && mark(&line[..at], &rest[1..], c) {
            at += 1;
        } else {
            out.push(c);
            at += c.len_utf8();
        }
    }
    out
}

/// Whether a `*` or `_` between `before` and `after` opens or closes emphasis.
fn mark(before: &str, after: &str, c: char) -> bool {
    let outer = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    let inner = |next: Option<char>| next.is_some_and(|next| !next.is_whitespace());
    let (left, right) = (
        before.trim_end_matches(c).chars().next_back(),
        after.trim_start_matches(c).chars().next(),
    );
    outer(left) && inner(right) || outer(right) && inner(left)
}

/// A link or image starting `text`: its label and length. One whose address holds a marked match
/// stays as written.
fn link(text: &str) -> Option<(&str, usize)> {
    let start = if text.starts_with("![") { 2 } else { 1 };
    if !text.starts_with('[') && start == 1 {
        return None;
    }
    let end = start + text[start..].find("](")?;
    let close = end + text[end..].find(')')?;
    let (label, address) = (&text[start..end], &text[end..close]);
    (!label.contains(['[', ']']) && !address.contains(['\u{2}', ' '])).then_some((label, close + 1))
}

/// A line without the marks that make it a heading, a quote or a list item, and whether it was a
/// heading.
fn bare(line: &str) -> (&str, bool) {
    let mut line = line.trim();
    loop {
        let rest = line.trim_start_matches('#');
        if (1..=6).contains(&(line.len() - rest.len())) && rest.starts_with([' ', '\t']) {
            return (rest.trim(), true);
        }
        let number = line.trim_start_matches(|c: char| c.is_ascii_digit());
        let next = ["> ", "- ", "* ", "+ ", "[ ] ", "[x] ", "[X] "]
            .iter()
            .find_map(|mark| line.strip_prefix(mark))
            .or_else(|| {
                (number.len() < line.len())
                    .then(|| number.strip_prefix(". ").or(number.strip_prefix(") ")))
                    .flatten()
            });
        match next {
            Some(next) => line = next.trim_start(),
            None => return (if line == ">" { "" } else { line }, false),
        }
    }
}

/// The dashes under a table's header, or a rule across the page.
fn is_rule(line: &str) -> bool {
    line.len() > 2
        && line
            .chars()
            .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '*' | '_' | '='))
}

fn is_row(line: &str) -> bool {
    line.len() > 1 && line.starts_with('|') || line.matches(" | ").count() > 1
}

fn cut(text: impl Iterator<Item = String>) -> String {
    let mut out = String::new();
    let mut count = 0;
    for line in text {
        for word in line.split_whitespace() {
            if count > 0 {
                out.push(' ');
                count += 1;
            }
            out.push_str(word);
            count += word.chars().count();
            if count > PREVIEW {
                let end = out
                    .char_indices()
                    .nth(PREVIEW)
                    .map_or(out.len(), |(i, _)| i);
                out.truncate(end);
                out.push('…');
                return out;
            }
        }
    }
    out
}

/// The start of an answer's prose. Headings stand in for an answer without any, and what is left
/// of code and tables for one without either.
pub fn reply_preview(text: &str) -> String {
    let (mut prose, mut headings) = (Vec::new(), Vec::new());
    let (mut length, mut fence) = (0, None);
    for line in text.lines() {
        let trimmed = line.trim_start();
        let mark = ["```", "~~~"]
            .into_iter()
            .find(|mark| trimmed.starts_with(mark));
        if mark.is_some() && (fence.is_none() || fence == mark) {
            fence = if fence.is_some() { None } else { mark };
            continue;
        }
        let (line, heading) = bare(line);
        if fence.is_some() || line.is_empty() || is_rule(line) || is_row(line) {
            continue;
        }
        let line = words(line);
        if heading {
            headings.push(line);
            continue;
        }
        length += line.len();
        prose.push(line);
        if length > PREVIEW * 4 {
            break;
        }
    }
    let shown = [prose, headings]
        .into_iter()
        .map(|lines| cut(lines.into_iter()))
        .find(|text| !text.is_empty());
    shown.unwrap_or_else(|| cut(std::iter::once(plain_snippet(text, PREVIEW * 4))))
}

/// A piece out of the middle of an answer, at most `limit` characters of it, all of its words
/// kept.
pub fn plain_snippet(text: &str, limit: usize) -> String {
    let end = text
        .char_indices()
        .nth(limit)
        .map_or(text.len(), |(i, _)| i);
    let lines = text[..end].lines().filter_map(|line| {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") || is_rule(trimmed) {
            return None;
        }
        let (line, _) = bare(line);
        if !is_row(line) {
            return Some(words(line));
        }
        let cells = line.split('|').map(|cell| words(cell.trim()));
        let cells: Vec<String> = cells.filter(|cell| !cell.is_empty()).collect();
        Some(cells.join(" · "))
    });
    lines
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_starts_at_the_first_prose() {
        let answer = "## Answer 24\n\nThe **cache key** in `module_24` is [stale](a.md), not *new*.\n\n```rust\nfn case_24() {}\n```\n\n| a | b |\n|--|--|\n| 1 | 2 |\n\n1. Then `a_b` and snake_case * 2";
        assert_eq!(
            reply_preview(answer),
            "The cache key in module_24 is stale, not new. Then a_b and snake_case * 2"
        );
        assert_eq!(reply_preview("# Only a title\n"), "Only a title");
        assert_eq!(reply_preview("```\nlet x = 1;\n```"), "let x = 1;");
        assert_eq!(
            reply_preview("| a | b |\n|--|--|\n| 1 | 2 |"),
            "a · b 1 · 2"
        );
        assert_eq!(
            reply_preview(&"word ".repeat(99)).chars().count(),
            PREVIEW + 1
        );
        assert_eq!(reply_preview(""), "");
    }

    #[test]
    fn a_snippet_keeps_its_words_and_marks() {
        assert_eq!(
            plain_snippet("key** in\n|--|--|\n| \u{2}cache\u{3} | `x` |\n## Next", 999),
            "key in \u{2}cache\u{3} · x Next"
        );
        assert_eq!(
            plain_snippet("[a](https://\u{2}x\u{3}.com)", 999),
            "[a](https://\u{2}x\u{3}.com)"
        );
    }
}

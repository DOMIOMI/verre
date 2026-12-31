//! Markdown that is still being written: the marks left open at its end are closed or left out,
//! so a link or bold words look from the start as they will once finished. Port of
//! `apps/web/src/lib/unfinishedMarkdown.ts`; both are checked against the same cases.

use std::borrow::Cow;

/// Past this a `[` is taken for a plain bracket.
const LONGEST_LABEL: usize = 200;

/// Marks opened at the end of `text` and not closed yet: closed when they already hold something,
/// left out when they do not. A link shows its label until its address is whole.
pub fn complete(text: &str) -> Cow<'_, str> {
    let Some(start) = last_inline(text) else {
        return Cow::Borrowed(text);
    };
    match finish(&text[start..].chars().collect::<Vec<_>>()) {
        Some(tail) => Cow::Owned(format!("{}{tail}", &text[..start])),
        None => Cow::Borrowed(text),
    }
}

/// Where the inline text of the last block begins; `None` inside a code block.
fn last_inline(text: &str) -> Option<usize> {
    let mut fence: Option<(char, usize, bool)> = None;
    let mut indented_code = false;
    let mut start = 0;
    let mut fresh = true;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let begin = at;
        at += line.len();
        if let Some((mark, len, quoted)) = fence {
            let quote = quote_len(line);
            if !quoted || quote > 0 {
                let body = line[if quoted { quote } else { 0 }..].trim();
                if body.len() >= len && body.chars().all(|c| c == mark) {
                    fence = None;
                    fresh = true;
                    start = at;
                }
                continue;
            }
            // A code block in a quote ends with the quote.
            fence = None;
            fresh = true;
        }
        if line.trim().is_empty() {
            fresh = true;
            indented_code = false;
            start = at;
            continue;
        }
        let marker = marker_len(line);
        let content = &line[marker..];
        if let Some(mark) = content.chars().next().filter(|c| matches!(c, '`' | '~')) {
            let len = content.chars().take_while(|c| *c == mark).count();
            let whole = line.ends_with('\n') || !content[len..].is_empty();
            if len >= 3 && (whole || mark == '~') && !content[len..].contains('`') {
                fence = Some((mark, len, line[..marker].contains('>')));
                continue;
            }
        }
        let plain = marker == leading_space(line);
        if plain && line.starts_with("    ") && (fresh || indented_code) {
            indented_code = true;
            fresh = false;
            continue;
        }
        if !plain || fresh || indented_code {
            start = begin + marker;
        }
        indented_code = false;
        if content.starts_with('|') {
            // Marks never reach from one table cell into the next.
            let cell = content.rfind('|').map_or(0, |bar| bar + 1);
            start = begin + marker + cell;
        }
        fresh = false;
    }
    (fence.is_none() && !indented_code).then_some(start.min(text.len()))
}

/// The length of the quote marks a line begins with.
fn quote_len(line: &str) -> usize {
    let mut at = 0;
    while line[at + leading_space(&line[at..])..].starts_with('>') {
        at += leading_space(&line[at..]) + 1;
    }
    at
}

fn leading_space(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

/// The length of what stands before the words of a line: spaces, quote marks, a list marker and
/// heading marks.
fn marker_len(line: &str) -> usize {
    let mut at = leading_space(line);
    loop {
        let rest = &line[at..];
        let next = if rest.starts_with('>') {
            1
        } else if rest.starts_with(['-', '+', '*']) {
            usize::from(rest[1..].starts_with([' ', '\t']))
        } else if rest.starts_with('#') {
            let hashes = rest.bytes().take_while(|b| *b == b'#').count();
            if rest[hashes..].starts_with([' ', '\t']) {
                hashes
            } else {
                0
            }
        } else {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let after = &rest[digits..];
            if (1..=9).contains(&digits)
                && after.starts_with(['.', ')'])
                && after[1..].starts_with([' ', '\t'])
            {
                digits + 1
            } else {
                0
            }
        };
        if next == 0 {
            return at;
        }
        at += next;
        at += leading_space(&line[at..]);
    }
}

enum Link {
    /// Finished, up to here.
    Whole(usize),
    Plain,
    /// No `]` yet.
    Label,
    /// The label ends here; its address may still come or is being written.
    Target(usize),
}

fn run(tail: &[char], at: usize) -> usize {
    tail[at..].iter().take_while(|c| **c == tail[at]).count()
}

/// Past the code span opening at `at`, or `None` when it is not closed.
fn code_end(tail: &[char], at: usize) -> Option<usize> {
    let len = run(tail, at);
    let mut next = at + len;
    while next < tail.len() {
        if tail[next] == '`' {
            let closing = run(tail, next);
            next += closing;
            if closing == len {
                return Some(next);
            }
        } else {
            next += 1;
        }
    }
    None
}

fn link(tail: &[char], at: usize) -> Link {
    let mut depth = 1;
    let mut next = at + 1;
    let end = loop {
        match tail.get(next) {
            None => {
                return if next - at > LONGEST_LABEL {
                    Link::Plain
                } else {
                    Link::Label
                };
            }
            Some('\\') => next += 1,
            Some('`') => match code_end(tail, next) {
                Some(end) => next = end - 1,
                None => return Link::Label,
            },
            Some('[') => depth += 1,
            Some(']') => {
                depth -= 1;
                if depth == 0 {
                    break next;
                }
            }
            _ => {}
        }
        next += 1;
    };
    match tail.get(end + 1) {
        None => Link::Target(end),
        Some('(') => {
            let mut depth = 1;
            let mut next = end + 2;
            while let Some(c) = tail.get(next) {
                match c {
                    '\\' => next += 1,
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    '\n' => return Link::Plain,
                    _ => {}
                }
                next += 1;
                if depth == 0 {
                    return Link::Whole(next);
                }
            }
            Link::Target(end)
        }
        Some(_) => Link::Plain,
    }
}

/// Whether a mark after `before` can open something: it starts a word. A star between digits is a
/// product and an underscore in a name is part of it.
fn can_follow(before: Option<char>) -> bool {
    before.is_none_or(|c| {
        c.is_whitespace()
            || !c.is_ascii()
            || matches!(c, '(' | '[' | '{' | '"' | '\'' | '*' | '_' | '~')
    })
}

fn starts_url(tail: &[char], at: usize) -> bool {
    ["http://", "https://"].iter().any(|scheme| {
        let mut chars = tail[at..].iter();
        scheme.chars().all(|c| chars.next() == Some(&c))
    })
}

fn finish(tail: &[char]) -> Option<String> {
    let mut end = tail.len();
    let mut dropped: Vec<usize> = Vec::new();
    let mut open: Vec<(char, usize, usize)> = Vec::new();
    let mut code = 0;
    let mut at = 0;
    while at < end {
        let c = tail[at];
        let before = at.checked_sub(1).map(|at| tail[at]);
        match c {
            '\\' => at += 2,
            '`' => {
                if let Some(closed) = code_end(&tail[..end], at) {
                    at = closed;
                    continue;
                }
                let len = run(&tail[..end], at);
                let mut last = end;
                // Half of the closing marks may be there.
                while last > at + len && tail[last - 1] == '`' {
                    last -= 1;
                }
                if tail[at + len..last].iter().all(|c| c.is_whitespace()) {
                    end = at;
                } else {
                    end = last;
                    code = len;
                }
                break;
            }
            '!' if tail.get(at + 1) == Some(&'[') && at + 1 < end => {
                match link(&tail[..end], at + 1) {
                    Link::Whole(next) => at = next,
                    Link::Plain => at += 2,
                    Link::Label | Link::Target(_) => {
                        end = at;
                        break;
                    }
                }
            }
            '[' if can_follow(before) => match link(&tail[..end], at) {
                Link::Whole(next) => at = next,
                Link::Plain => at += 1,
                // It may be the box of a task.
                Link::Label | Link::Target(_) if at == 0 && end <= 3 => {
                    end = 0;
                    break;
                }
                Link::Label => {
                    dropped.push(at);
                    at += 1;
                }
                Link::Target(label) => {
                    dropped.push(at);
                    end = label;
                    at += 1;
                }
            },
            'h' if starts_url(&tail[..end], at) => {
                while at < end && !tail[at].is_whitespace() && !matches!(tail[at], '*' | ')' | '>')
                {
                    at += 1;
                }
            }
            '*' | '_' | '~' => {
                let len = run(&tail[..end], at);
                let after = tail[..end].get(at + len).copied();
                let closes = before.is_some_and(|c| !c.is_whitespace())
                    && (c != '_' || after.is_none_or(|c| !c.is_alphanumeric()));
                let opened = open.iter().rposition(|(mark, ..)| *mark == c);
                if let Some(opened) = opened.filter(|_| closes) {
                    if len >= open[opened].1 {
                        open.truncate(opened);
                    } else if after.is_none() {
                        end = at;
                        break;
                    }
                } else if can_follow(before) && (c != '~' || len == 2) {
                    match after {
                        Some(after) if !after.is_whitespace() => open.push((c, len, at)),
                        // Nothing is marked yet.
                        None => {
                            end = at;
                            break;
                        }
                        Some(_) => {}
                    }
                }
                at += len;
            }
            _ => at += 1,
        }
    }
    if end == tail.len() && dropped.is_empty() && open.is_empty() && code == 0 {
        return None;
    }
    let mut out = String::with_capacity(tail.len() + 8);
    let mut starts: Vec<usize> = Vec::with_capacity(open.len());
    for (at, c) in tail[..end].iter().enumerate() {
        if open
            .get(starts.len())
            .is_some_and(|(_, _, from)| *from == at)
        {
            starts.push(out.len());
        }
        if !dropped.contains(&at) {
            out.push(*c);
        }
    }
    if code > 0 {
        out.push_str(&"`".repeat(code));
    }
    for ((mark, len, _), start) in open.iter().zip(starts).rev() {
        let content = out.trim_end().len();
        if content <= start + len {
            out.truncate(start);
        } else {
            out.insert_str(content, &mark.to_string().repeat(*len));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::complete;

    /// The same cases as `apps/web/src/lib/unfinishedMarkdown.test.ts`.
    const CASES: &str = include_str!("../../../apps/web/src/lib/unfinishedMarkdown.cases.json");

    #[test]
    fn unfinished_marks_look_as_they_will() {
        let cases: Vec<(String, String)> = serde_json::from_str(CASES).unwrap();
        for (written, shown) in cases {
            assert_eq!(complete(&written), shown, "{written:?}");
        }
    }

    #[test]
    fn any_prefix_of_a_document_can_be_completed() {
        let text = "# T *a*\n\n- [ ] **b `c` [d *e*](https://f.g/_h_)** ~~i~~\n\n| a | **b** |\n|---|---|\n| _c_ | ![d](e) |\n\n```rust\nlet a = b[0] * *c;\n```\n\n> 1. 好**的**`x``y`` z`\\*";
        for (at, _) in text.char_indices() {
            complete(&text[..at]);
        }
        assert_eq!(complete(text), text);
    }
}

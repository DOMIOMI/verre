//! Math delimiters as the web's Markdown lexer finds them (`components/chat/math.ts`). The core
//! leaves formulas out of find counts, so it and the clients have to agree on what one is.

/// The TeX of a delimited math source and whether it is set in display style.
pub fn delimited(raw: &str) -> Option<(&str, bool)> {
    let raw = raw.trim();
    let inside = |open: &str, close: &str| raw.strip_prefix(open)?.strip_suffix(close);
    let (tex, display) = if raw.starts_with("$$") {
        (inside("$$", "$$")?, true)
    } else if raw.starts_with('$') {
        (inside("$", "$")?, false)
    } else if raw.starts_with("\\[") {
        (inside("\\[", "\\]")?, true)
    } else {
        (inside("\\(", "\\)")?, false)
    };
    let tex = tex.trim();
    (!tex.is_empty()).then_some((tex, display))
}

/// Whether a `$…$` body is math rather than money or prose.
fn valid_dollar(body: &str, previous: Option<char>, next: Option<char>) -> bool {
    let edge = |c: char| c.is_ascii_alphanumeric() || c == '$';
    let digits = |c: char| c.is_ascii_digit() || c == ',' || c == '.';
    !body.is_empty()
        && !body.starts_with(char::is_whitespace)
        && !body.ends_with(char::is_whitespace)
        && !body.ends_with('\\')
        && !previous.is_some_and(|c| edge(c) || c == '\\')
        && !next.is_some_and(|c| edge(c) || c == '{')
        && !(body.starts_with(|c: char| c.is_ascii_digit())
            && (body.chars().all(digits)
                || body.contains(char::is_whitespace)
                    && !body.contains(|c| "\\^_{}=+-*/<>|".contains(c))))
}

/// Whether byte `at` is past the host of a bare URL, which is shown as written.
fn in_url(text: &str, at: usize) -> bool {
    let word = text[..at]
        .rsplit(|c: char| !c.is_ascii_graphic() || "<>\"`\\{}|".contains(c))
        .next()
        .unwrap_or_default()
        .trim_start_matches(['(', '*', '_', '~'])
        .to_ascii_lowercase();
    ["http://", "https://", "www."]
        .iter()
        .filter_map(|prefix| word.strip_prefix(prefix))
        .any(|rest| {
            rest.find(['/', '?', '#'])
                .is_some_and(|end| end > 0 && !rest[..end].contains('$'))
        })
}

/// The length of the math that starts at byte `at` of a run of prose.
pub fn inline_len(text: &str, at: usize) -> Option<usize> {
    let rest = &text[at..];
    if rest.starts_with('$') && in_url(text, at) {
        return None;
    }
    let closed = |close: &str, from: usize| {
        let end = from + rest.get(from..)?.find(close)?;
        Some(end + close.len())
    };
    let first = |open: usize| {
        open + rest
            .get(open..)
            .and_then(|r| r.chars().next())
            .map_or(1, char::len_utf8)
    };
    let len = if let Some(after) = rest.strip_prefix("$$") {
        if after.starts_with('$') {
            return None;
        }
        let mut from = first(2);
        loop {
            let end = closed("$$", from)?;
            if !rest[end..].starts_with('$') {
                break end;
            }
            from = end - 1;
        }
    } else if rest.starts_with("\\[") {
        closed("\\]", first(2))?
    } else if rest.starts_with("\\(") {
        let len = closed("\\)", first(2))?;
        if rest[..len].contains('\n') {
            return None;
        }
        len
    } else if rest.starts_with('$') {
        let mut chars = rest.char_indices().skip(1);
        let end = loop {
            match chars.next()? {
                (_, '\n') => return None,
                (_, '\\') => {
                    chars.next();
                }
                (i, '$') => break i,
                _ => {}
            }
        };
        let previous = text[..at].chars().next_back();
        if !valid_dollar(&rest[1..end], previous, rest[end + 1..].chars().next()) {
            return None;
        }
        end + 1
    } else {
        return None;
    };
    delimited(&rest[..len]).map(|_| len)
}

/// A display block on lines of its own starting at `text`: the length of its source and of
/// what it takes from `text`, its last line break included.
pub fn block_len(text: &str) -> Option<(usize, usize)> {
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    let opening = first.trim();
    let close = match opening.get(..2)? {
        "$$" => "$$",
        "\\[" => "\\]",
        _ => return None,
    };
    let source = |taken: usize| (text[..taken].trim_end().len(), taken);
    if opening.len() > 2 {
        let whole = opening.len() >= 5 && opening.ends_with(close);
        return (whole && delimited(opening).is_some()).then(|| source(first.len()));
    }
    let mut taken = first.len();
    for line in lines {
        taken += line.len();
        if line.trim() == close && delimited(&text[..taken]).is_some() {
            return Some(source(taken));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < text.len() {
            match inline_len(text, at) {
                Some(len) => {
                    out.push(&text[at..at + len]);
                    at += len;
                }
                None => at += text[at..].chars().next().unwrap().len_utf8(),
            }
        }
        out
    }

    #[test]
    fn finds_every_delimiter_form() {
        assert_eq!(
            found(r"a $x_1$, $$y$$, \(z\) and \[w\]."),
            ["$x_1$", "$$y$$", r"\(z\)", r"\[w\]"]
        );
        assert_eq!(found("公式 $\\alpha$。"), ["$\\alpha$"]);
        assert_eq!(found("$$\na\n$$ then"), ["$$\na\n$$"]);
    }

    #[test]
    fn leaves_money_and_unclosed_delimiters() {
        for text in [
            "$5 and $10",
            "costs $5, or $6.",
            "$100$",
            "a$x$",
            "$ x $",
            "$x$y",
            "$x",
            "$$x",
            r"\(x",
            r"\[x",
            "$x\ny$",
            "$5 a day$",
            "$$$$",
            "echo $PATH:$HOME",
            "costs $100/$200 per month",
            "set $A=$B now",
            "$5,$10",
        ] {
            assert!(found(text).is_empty(), "{text:?} gave {:?}", found(text));
        }
        assert_eq!(found("$5 and $10 with $x$"), ["$x$"]);
        assert_eq!(found("$2x + 1$"), ["$2x + 1$"]);
    }

    #[test]
    fn leaves_dollars_in_a_bare_url() {
        for text in [
            "see http://x.test/$a$ now",
            "(https://x.test/q?v=$a$)",
            "**www.x.test/#$a$**",
            "见HTTP://x.test/$$a$$",
        ] {
            assert!(found(text).is_empty(), "{text:?} gave {:?}", found(text));
        }
        assert_eq!(found("see http://x.test/ $a$"), ["$a$"]);
        assert_eq!(found("见 http://x.test/，价格$a$"), ["$a$"]);
        assert_eq!(found(r"http://x.test/\(a\)"), [r"\(a\)"]);
        assert_eq!(found("[docs](http://x.test/)$a$"), ["$a$"]);
    }

    #[test]
    fn finds_blocks_on_their_own_lines() {
        assert_eq!(block_len("$$\na\n\nb\n$$\nrest"), Some((10, 11)));
        assert_eq!(block_len("  \\[ a \\]  \nrest"), Some((9, 12)));
        assert_eq!(block_len("$$x$$"), Some((5, 5)));
        assert_eq!(block_len("$$x$$ and text"), None);
        assert_eq!(block_len("$$\nstreaming"), None);
        assert_eq!(block_len("$$\n\n$$"), None);
    }
}

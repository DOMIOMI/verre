//! Math delimiters as the web's Markdown lexer finds them (`components/chat/math.ts`). The
//! display rewrite wraps each one so the renderer's parser yields a math node that holds the
//! source as typed, delimiters included.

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

/// The length of the math that starts at byte `at` of a run of prose.
pub fn inline_len(text: &str, at: usize) -> Option<usize> {
    let rest = &text[at..];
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

fn longest_dollar_run(text: &str) -> Vec<usize> {
    text.split(|c| c != '$')
        .map(str::len)
        .filter(|&len| len > 0)
        .collect()
}

/// `raw` as inline math whose value is `raw` itself, on one line.
pub fn wrap_inline(raw: &str) -> String {
    let runs = longest_dollar_run(raw);
    let marks = "$".repeat((1..).find(|n| !runs.contains(n)).unwrap_or(1));
    let raw = raw.replace("\r\n", " ").replace('\n', " ");
    format!("{marks} {raw} {marks}")
}

/// `raw`, whole lines, as a math block whose value is `raw` without its indentation.
pub fn wrap_block(raw: &str) -> String {
    let longest = longest_dollar_run(raw).into_iter().max().unwrap_or(0);
    let marks = "$".repeat((longest + 1).max(3));
    let indent = &raw[..raw.len() - raw.trim_start_matches(' ').len()];
    format!("{indent}{marks}\n{raw}\n{indent}{marks}\n")
}

/// Whether a fence's language names math.
pub fn is_math_lang(lang: &str) -> bool {
    lang.split_whitespace()
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("math"))
}

/// Whether the source of a fenced block ends with its closing fence.
pub fn is_closed_fence(source: &str) -> bool {
    // A fence inside a quote carries the quote marks on every line.
    let strip = |line: &str| line.trim_start_matches([' ', '>']).trim_end().to_owned();
    let mut lines = source.trim_end().lines();
    let Some(open) = lines.next().map(strip) else {
        return false;
    };
    let Some(mark) = open.chars().next().filter(|c| matches!(c, '`' | '~')) else {
        return false;
    };
    let run = open.chars().take_while(|&c| c == mark).count();
    lines
        .next_back()
        .map(strip)
        .is_some_and(|last| last.len() >= run && run >= 3 && last.chars().all(|c| c == mark))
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
        ] {
            assert!(found(text).is_empty(), "{text:?} gave {:?}", found(text));
        }
        assert_eq!(found("$5 and $10 with $x$"), ["$x$"]);
        assert_eq!(found("$2x + 1$"), ["$2x + 1$"]);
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

    #[test]
    fn splits_delimiters_from_tex() {
        assert_eq!(delimited("$$\n a \n$$"), Some(("a", true)));
        assert_eq!(delimited(r"\(a\)"), Some(("a", false)));
        assert_eq!(delimited("a"), None);
        assert_eq!(wrap_inline("$x$"), "$$ $x$ $$");
        assert_eq!(wrap_inline(r"\(x\)"), r"$ \(x\) $");
        assert_eq!(wrap_block("$$\nx\n$$"), "$$$\n$$\nx\n$$\n$$$\n");
    }

    #[test]
    fn knows_closed_fences() {
        assert!(is_closed_fence("```mermaid\ngraph TD\n```"));
        assert!(is_closed_fence("> ~~~math\n> x\n> ~~~~"));
        assert!(!is_closed_fence("```math\nx"));
        assert!(!is_closed_fence("````math\nx\n```"));
        assert!(!is_closed_fence("```math"));
        assert!(is_math_lang("Math extra") && !is_math_lang("mathml"));
    }
}

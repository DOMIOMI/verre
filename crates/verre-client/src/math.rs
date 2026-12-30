//! Math delimiters as the web's Markdown lexer finds them (`components/chat/math.ts`). The
//! display rewrite wraps each one so the renderer's parser yields a math node that holds the
//! source as typed, delimiters included.

pub use verre_proto::math::{block_len, delimited, inline_len};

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

/// A formula's number, taken out of TeX that has just one and just one line: the rest, and the
/// number as TeX of its own.
pub fn numbered(tex: &str) -> Option<(String, String)> {
    let start = tex.find("\\tag")?;
    let after = &tex[start + 4..];
    let (bare, after) = match after.strip_prefix('*') {
        Some(after) => (true, after),
        None => (false, after),
    };
    let inner = after.trim_start().strip_prefix('{')?;
    let mut depth = 1;
    let mut escaped = false;
    let end = inner.char_indices().find_map(|(at, ch)| {
        match ch {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        (depth == 0).then_some(at)
    })?;
    let label = &inner[..end];
    let rest = format!("{}{}", &tex[..start], &inner[end + 1..]);
    if label.trim().is_empty() || rest.contains("\\tag") || rest.contains("\\\\") {
        return None;
    }
    let label = if bare {
        format!("\\text{{{label}}}")
    } else {
        format!("\\text{{({label})}}")
    };
    Some((rest.trim().to_owned(), label))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_out_the_one_number_of_a_line() {
        let numbered = |tex| super::numbered(tex);
        let pair = |rest: &str, label: &str| Some((rest.to_owned(), label.to_owned()));
        assert_eq!(numbered("E=mc^2 \\tag{1}"), pair("E=mc^2", "\\text{(1)}"));
        assert_eq!(numbered("a\\tag*{A{b}}"), pair("a", "\\text{A{b}}"));
        assert_eq!(numbered("a \\tag{1} \\tag{2}"), None);
        assert_eq!(numbered("a \\\\ b \\tag{1}"), None);
        assert_eq!(numbered("a \\tag{1"), None);
        assert_eq!(numbered("a"), None);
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

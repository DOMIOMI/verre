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

#[cfg(test)]
mod tests {
    use super::*;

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

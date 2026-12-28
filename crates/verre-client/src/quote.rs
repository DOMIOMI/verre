//! Quoting selected message text, ported from `apps/web/src/lib/quote.ts`.

/// The block quoting a selection, when it can be quoted: any text that takes in part of an
/// agent answer, across messages too.
pub fn quote_block(selected: &str, answer: bool) -> Option<String> {
    (answer && !selected.trim().is_empty()).then(|| quote_markdown(selected))
}

/// A Markdown blockquote of the selected lines, keeping indentation, trailing spaces and inner
/// blank lines, so quoted code keeps its shape.
pub fn quote_markdown(selected: &str) -> String {
    let text = selected.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    let filled = |line: &&str| !line.trim().is_empty();
    let Some(first) = lines.iter().position(filled) else {
        return String::new();
    };
    let last = lines.iter().rposition(filled).unwrap_or(first);
    lines[first..=last]
        .iter()
        .map(|line| {
            if filled(line) {
                format!("> {line}")
            } else {
                ">".to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Puts `block` in place of the bytes `start..end`, on lines of its own with a blank line around
/// it, and returns the text with the caret at the start of the paragraph after the block.
pub fn insert_block(text: &str, start: usize, end: usize, block: &str) -> (String, usize) {
    let boundary = |mut at: usize| {
        at = at.min(text.len());
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    };
    let start = boundary(start);
    let before = &text[..start];
    let after = &text[boundary(end).max(start)..];
    let lead = if before.is_empty() || before.ends_with("\n\n") {
        ""
    } else if before.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    let tail = if after.starts_with("\n\n") {
        ""
    } else if after.starts_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    let head = format!("{before}{lead}{block}");
    let caret = head.len() + 2;
    (format!("{head}{tail}{after}"), caret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_keeps_the_shape_of_the_selection() {
        assert_eq!(
            quote_markdown("\r\n\n  fn a() {\r\n\r\n    b  \n  }\n\n"),
            ">   fn a() {\n>\n>     b  \n>   }"
        );
        assert_eq!(quote_markdown(" \n "), "");
    }

    #[test]
    fn a_block_gets_its_own_paragraph() {
        assert_eq!(insert_block("", 0, 0, "> q"), ("> q\n\n".into(), 5));
        assert_eq!(insert_block("ab", 1, 1, "> q"), ("a\n\n> q\n\nb".into(), 8));
        assert_eq!(
            insert_block("a\n\n\nb", 2, 2, "> q"),
            ("a\n\n> q\n\nb".into(), 8)
        );
        assert_eq!(
            insert_block("one two", 4, 7, "> q"),
            ("one \n\n> q\n\n".into(), 11)
        );
        assert_eq!(insert_block("é", 1, 1, "> q").0, "> q\n\né");
    }

    #[test]
    fn only_a_selection_with_agent_text_is_quoted() {
        assert_eq!(quote_block("a\nb", true), Some("> a\n> b".into()));
        assert_eq!(quote_block("hi", false), None);
        assert_eq!(quote_block("  ", true), None);
    }
}

//! Quoting selected message text, ported from `apps/web/src/lib/quote.ts`.

/// The text selected in one message. A selection across messages has one part per message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedPart {
    pub item_id: String,
    /// Whether the message is an agent answer.
    pub answer: bool,
    /// The selected text as rendered.
    pub text: String,
}

/// The block quoting a selection, when it can be quoted: so far, text of one agent answer.
pub fn quote_block(parts: &[SelectedPart]) -> Option<String> {
    match parts {
        [part] if part.answer && !part.text.trim().is_empty() => Some(quote_markdown(&part.text)),
        _ => None,
    }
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
    fn only_text_of_one_agent_answer_is_quoted() {
        let part = |answer, text: &str| SelectedPart {
            item_id: "a".into(),
            answer,
            text: text.into(),
        };
        assert_eq!(quote_block(&[part(true, "hi")]), Some("> hi".into()));
        assert_eq!(quote_block(&[part(false, "hi")]), None);
        assert_eq!(quote_block(&[part(true, "  ")]), None);
        assert_eq!(quote_block(&[part(true, "a"), part(true, "b")]), None);
        assert_eq!(quote_block(&[]), None);
    }
}

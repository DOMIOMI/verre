//! What a command printed, as a terminal would leave it on screen
//! (`apps/web/src/lib/terminalText.ts`).

use std::ops::Range;

use crate::selection;

/// The colours of a terminal, as far as the theme has one of its own for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Gray,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub color: Option<Color>,
    pub bold: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
}

fn apply(style: &mut Style, parameters: &str) {
    let mut codes = parameters
        .split([';', ':'])
        .map(|code| code.parse::<u32>().unwrap_or(0));
    while let Some(code) = codes.next() {
        match code {
            0 => *style = Style::default(),
            1 => style.bold = true,
            2 | 90 => style.color = Some(Color::Gray),
            22 => {
                style.bold = false;
                style.color = style.color.filter(|color| *color != Color::Gray);
            }
            30 | 37 | 39 | 97 => style.color = None,
            31 | 91 => style.color = Some(Color::Red),
            32 | 92 => style.color = Some(Color::Green),
            33 | 93 => style.color = Some(Color::Yellow),
            34 | 36 | 94 | 96 => style.color = Some(Color::Blue),
            35 | 95 => style.color = Some(Color::Magenta),
            // A colour of a larger palette: the first eight are the same, others have no name.
            38 | 48 => {
                let index = match codes.next() {
                    Some(5) => codes.next().unwrap_or(0),
                    Some(2) => {
                        codes.by_ref().take(3).for_each(drop);
                        continue;
                    }
                    _ => continue,
                };
                if code == 38 && index < 16 {
                    let base = if index < 8 { 30 + index } else { 82 + index };
                    apply(style, &base.to_string());
                }
            }
            _ => {}
        }
    }
}

/// The length of the control sequence after an escape character, and the parameters of one that
/// sets colours.
fn sequence(rest: &str) -> (usize, Option<&str>) {
    match rest.chars().next() {
        Some('[') => {
            let end = rest[1..].find(|c: char| ('@'..='~').contains(&c));
            match end {
                Some(end) => (
                    end + 2,
                    rest[1 + end..].starts_with('m').then(|| &rest[1..1 + end]),
                ),
                None => (rest.len(), None),
            }
        }
        // A title or a link, up to a bell or the terminator.
        Some(']') => {
            let bell = rest.find('\u{7}').map(|at| at + 1);
            let end = rest.find("\u{1b}\\").map(|at| at + 2);
            let len = match (bell, end) {
                (Some(a), Some(b)) => a.min(b),
                (a, b) => a.or(b).unwrap_or(rest.len()),
            };
            (len, None)
        }
        Some('(' | ')' | '#' | '%') => {
            let mut chars = rest.char_indices().skip(2);
            (chars.next().map_or(rest.len(), |(at, _)| at), None)
        }
        Some(c) => (c.len_utf8(), None),
        None => (0, None),
    }
}

/// Without the code fence an agent put around the whole of it.
fn unfenced(text: &str) -> &str {
    let trimmed = text.trim_matches(['\n', '\r']);
    let ticks = trimmed.len() - trimmed.trim_start_matches('`').len();
    if ticks < 3 {
        return text;
    }
    let (fence, rest) = trimmed.split_at(ticks);
    let Some((info, body)) = rest.split_once('\n') else {
        return text;
    };
    let inner = body.strip_suffix(fence).filter(|inner| {
        !info.contains('`')
            && (inner.is_empty() || inner.ends_with('\n'))
            && !inner
                .lines()
                .any(|line| line.trim_start().starts_with(fence))
    });
    inner.map_or(text, |inner| inner.strip_suffix('\n').unwrap_or(inner))
}

/// `text` in runs of one style: colours read, other control codes dropped, and a line that was
/// written over shown as it ended.
fn spans(text: &str) -> Vec<Span> {
    if !text.contains(['\u{1b}', '\r', '\u{8}']) {
        return vec![Span {
            text: text.to_owned(),
            style: Style::default(),
        }];
    }
    let mut style = Style::default();
    let mut out: Vec<Span> = Vec::new();
    let mut line: Vec<(char, Style)> = Vec::new();
    let mut column = 0;
    let flush = |line: &mut Vec<(char, Style)>, out: &mut Vec<Span>| {
        for (c, style) in line.drain(..) {
            match out.last_mut().filter(|span| span.style == style) {
                Some(span) => span.text.push(c),
                None => out.push(Span {
                    text: c.to_string(),
                    style,
                }),
            }
        }
    };
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        at += c.len_utf8();
        match c {
            '\u{1b}' => {
                let rest = &text[at..];
                let (len, colours) = sequence(rest);
                if let Some(parameters) = colours {
                    apply(&mut style, parameters);
                } else if rest[..len].starts_with('[') && rest[..len].ends_with('K') {
                    if rest[..len] == *"[2K" {
                        line.clear();
                        column = 0;
                    } else {
                        line.truncate(column);
                    }
                }
                at += len;
            }
            '\r' => column = 0,
            '\u{8}' => column = column.saturating_sub(1),
            '\n' => {
                line.push(('\n', Style::default()));
                flush(&mut line, &mut out);
                column = 0;
            }
            c => {
                match line.get_mut(column) {
                    Some(cell) => *cell = (c, style),
                    None => line.push((c, style)),
                }
                column += 1;
            }
        }
    }
    flush(&mut line, &mut out);
    out
}

pub fn plain(text: &str) -> String {
    spans(unfenced(text))
        .into_iter()
        .map(|span| span.text)
        .collect()
}

/// The part of `text` a box draws, where its styles are, and whether lines were left out.
pub fn shown(text: &str) -> (String, Vec<(Range<usize>, Style)>, bool) {
    let (cut, truncated) = selection::shown(unfenced(text));
    let mut out = String::new();
    let mut styles = Vec::new();
    for span in spans(&cut) {
        let start = out.len();
        out.push_str(&span.text);
        if span.style != Style::default() {
            styles.push((start..out.len(), span.style));
        }
    }
    (out, styles, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_colours_and_drops_other_codes() {
        let shown = spans("\u{1b}[32m✓\u{1b}[0m passed \u{1b}[1;31m2\u{1b}[22m\u{1b}[39m\u{1b}[?25l\u{1b}]0;title\u{7}!");
        let brief: Vec<_> = shown
            .iter()
            .map(|s| (s.text.as_str(), s.style.color, s.style.bold))
            .collect();
        assert_eq!(
            brief,
            [
                ("✓", Some(Color::Green), false),
                (" passed ", None, false),
                ("2", Some(Color::Red), true),
                ("!", None, false),
            ]
        );
        let palette = spans("\u{1b}[38;5;9ma\u{1b}[38;2;1;2;3mb");
        assert_eq!(palette.len(), 1);
        assert_eq!(palette[0].style.color, Some(Color::Red));
    }

    #[test]
    fn a_line_written_over_shows_how_it_ended() {
        assert_eq!(plain("10%\r20%\r100%\ndone"), "100%\ndone");
        assert_eq!(plain("long text\r\u{1b}[Kok"), "ok");
        assert_eq!(plain("a\r\nb\r\n"), "a\nb\n");
        assert_eq!(plain("\u{1b}[31"), "");
    }

    #[test]
    fn says_where_the_styles_are() {
        let (text, styles, truncated) = shown("```\na\r\n\u{1b}[31m错\u{1b}[0m!\n```");
        assert_eq!(text, "a\n错!");
        assert_eq!(styles.len(), 1);
        assert_eq!(&text[styles[0].0.clone()], "错");
        assert!(!truncated);
    }

    #[test]
    fn takes_off_a_fence_around_everything() {
        assert_eq!(plain("```console\nok\n```"), "ok");
        assert_eq!(plain("````\n```\nx\n```\n````\n"), "```\nx\n```");
        for kept in ["```\na\n```\nb\n```\nc\n```", "```x```", "a\n```\nb\n```"] {
            assert_eq!(plain(kept), kept);
        }
    }
}

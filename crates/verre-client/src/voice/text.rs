//! Joining transcripts, placing them in a draft and naming context terms.

/// A model or download size: KB under a megabyte, GB from 1000 MB.
pub fn size_label(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if bytes > 0 && bytes < 1024 * 1024 {
        format!("{} KB", (bytes as f64 / 1024.0).round().max(1.0))
    } else if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{} MB", mb.round().max(1.0))
    }
}

/// Short, already visible names that bias recognition: the project folder and the agent.
pub fn context_terms(cwd: Option<&str>, agent_name: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |value: &str| {
        let value = value.trim();
        if value.is_empty()
            || value.encode_utf16().count() > 48
            || value.contains(['/', '\\', ',', '=', '\r', '\n'])
        {
            return;
        }
        if !out.iter().any(|s| s.to_lowercase() == value.to_lowercase()) {
            out.push(value.to_owned());
        }
    };
    if let Some(cwd) = cwd {
        let base = cwd
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default();
        if !scratch_name(base) && base != "scratch" && base != ".verre" {
            push(base);
        }
    }
    if let Some(agent) = agent_name {
        push(agent);
    }
    out
}

/// `2026-12-15-name-a1b2c3`, the folder of a quick chat.
fn scratch_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() < 18 {
        return false;
    }
    let date = bytes[..11].iter().enumerate().all(|(i, b)| match i {
        4 | 7 | 10 => *b == b'-',
        _ => b.is_ascii_digit(),
    });
    let tail = &bytes[bytes.len() - 7..];
    date && tail[0] == b'-' && tail[1..].iter().all(u8::is_ascii_hexdigit)
}

fn cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}')
}

fn latin_end(c: char) -> bool {
    c.is_ascii_alphanumeric() || ".,!?;:".contains(c)
}

/// Joins two transcribed segments; after a forced cut the repeated boundary is removed.
pub fn stitch_transcript(existing: &str, incoming: &str, overlapped: bool) -> String {
    let left = existing.trim_end();
    let mut right = incoming.trim_start();
    if left.is_empty() {
        return right.to_owned();
    }
    if right.is_empty() {
        return left.to_owned();
    }
    if overlapped {
        right = trim_overlap_prefix(left, right);
        if right.is_empty() {
            return left.to_owned();
        }
    }
    let (Some(last), Some(first)) = (left.chars().next_back(), right.chars().next()) else {
        return left.to_owned();
    };
    let space = (latin_end(last) && first.is_ascii_alphanumeric())
        || (cjk(last) && first.is_ascii_alphanumeric())
        || (last.is_ascii_alphanumeric() && cjk(first));
    format!("{left}{}{right}", if space { " " } else { "" })
}

const PUNCTUATION: &str = ",，.。、;；:：!！?？…~～-";

fn punct(c: char) -> bool {
    PUNCTUATION.contains(c)
}

fn trim_overlap_prefix<'a>(left: &str, right: &'a str) -> &'a str {
    let tail_at = left.char_indices().rev().nth(39).map_or(0, |(i, _)| i);
    let trimmed = left[tail_at..].trim_matches(|c: char| c.is_whitespace() || punct(c));
    let mut left_norm: Vec<char> = Vec::new();
    for c in trimmed.chars() {
        if !c.is_whitespace() {
            left_norm.extend(c.to_lowercase().next());
        } else if left_norm.last() != Some(&' ') {
            left_norm.push(' ');
        }
    }
    if left_norm.len() < 2 {
        return right;
    }

    // Each normalized character remembers where it ends in `right`.
    let mut right_norm: Vec<char> = Vec::new();
    let mut ends: Vec<usize> = Vec::new();
    for (at, c) in right.char_indices() {
        if right_norm.len() >= 40 {
            break;
        }
        let end = at + c.len_utf8();
        if c.is_whitespace() {
            if right_norm.last().is_some_and(|last| *last != ' ') {
                right_norm.push(' ');
                ends.push(end);
            }
            continue;
        }
        if right_norm.is_empty() && punct(c) {
            continue;
        }
        right_norm.push(c.to_lowercase().next().unwrap_or(c));
        ends.push(end);
    }
    let longest = left_norm.len().min(right_norm.len()).min(28);
    for len in (2..=longest).rev() {
        let candidate = &right_norm[..len];
        if !left_norm.ends_with(candidate) {
            continue;
        }
        if candidate.iter().all(char::is_ascii) {
            let letters = candidate.iter().collect::<String>();
            let alnum = |c: &char| c.is_ascii_lowercase() || c.is_ascii_digit();
            if letters.trim().len() < 3
                || right_norm.get(len).is_some_and(alnum)
                || (left_norm.len() > len && alnum(&left_norm[left_norm.len() - len - 1]))
            {
                continue;
            }
        }
        let tail = &right[ends[len - 1]..];
        return if left.ends_with(punct) {
            tail.trim_start_matches(|c: char| c.is_whitespace() || punct(c))
        } else {
            tail.trim_start()
        };
    }
    right
}

/// Where this session's transcript sits in the draft, as a byte offset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inserted {
    pub draft: String,
    pub caret: usize,
    pub span: Span,
}

/// Replaces `previous` with `spoken`, or puts it over the selection. `None` when the user
/// changed the text `previous` covered.
pub fn insert_transcript(
    draft: &str,
    selection: std::ops::Range<usize>,
    spoken: &str,
    previous: Option<&Span>,
) -> Option<Inserted> {
    let (start, end, lead, trail) = match previous {
        Some(span) => {
            // Typing before the transcript moved it; the closest copy is the one meant.
            let (start, _) = draft
                .match_indices(span.text.as_str())
                .min_by_key(|(at, _)| at.abs_diff(span.start))?;
            (start, start + span.text.len(), "", "")
        }
        None => {
            let boundary = |mut at: usize| {
                at = at.min(draft.len());
                while !draft.is_char_boundary(at) {
                    at -= 1;
                }
                at
            };
            let (start, end) = (boundary(selection.start), boundary(selection.end));
            let lead = draft[..start].ends_with(latin_end)
                && spoken.starts_with(|c: char| c.is_ascii_alphanumeric());
            let trail = draft[end..].starts_with(|c: char| c.is_ascii_alphanumeric())
                && spoken.ends_with(|c: char| c.is_ascii_alphanumeric());
            (
                start,
                end,
                if lead { " " } else { "" },
                if trail { " " } else { "" },
            )
        }
    };
    let inserted = format!("{lead}{spoken}{trail}");
    Some(Inserted {
        draft: format!("{}{inserted}{}", &draft[..start], &draft[end..]),
        caret: start + inserted.len(),
        span: Span {
            start: start + lead.len(),
            text: spoken.to_owned(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stitches_overlaps_without_losing_speech() {
        let cases = [
            (
                "帮我看一下历史会话读取",
                "会话读取逻辑为什么不一致",
                true,
                "帮我看一下历史会话读取逻辑为什么不一致",
            ),
            (
                "Check the GitHub Actions",
                "GitHub Actions workflow please",
                true,
                "Check the GitHub Actions workflow please",
            ),
            (
                "用 Rust 和",
                "Tauri 来实现",
                false,
                "用 Rust 和 Tauri 来实现",
            ),
            ("不要提交。", "提交。", true, "不要提交。"),
            ("Run git.", "git. Then test.", true, "Run git. Then test."),
            ("不要修改", "修改这个文件", true, "不要修改这个文件"),
            (
                "不要修改。",
                "修改，然后测试。",
                true,
                "不要修改。然后测试。",
            ),
            (
                "Check Rust!",
                "rust! Next step.",
                true,
                "Check Rust! Next step.",
            ),
            ("第一句", "第一句重复确认", false, "第一句第一句重复确认"),
        ];
        for (left, right, overlapped, joined) in cases {
            assert_eq!(stitch_transcript(left, right, overlapped), joined);
        }
    }

    #[test]
    fn labels_sizes_as_the_web_does() {
        assert_eq!(size_label(0), "1 MB");
        assert_eq!(size_label(1536), "2 KB");
        assert_eq!(size_label(1000 << 20), "1.0 GB");
        assert_eq!(size_label(999 << 20), "999 MB");
    }

    #[test]
    fn keeps_visible_project_and_agent_names_but_no_scratch_folders() {
        assert_eq!(
            context_terms(Some(r"D:\Dev\Projects\verre"), Some("Claude Code")),
            ["verre", "Claude Code"]
        );
        assert_eq!(
            context_terms(
                Some(r"C:\Users\c\.verre\scratch\2026-12-15-foo-a1b2c3"),
                Some("Codex")
            ),
            ["Codex"]
        );
        assert_eq!(context_terms(None, Some("Antigravity")), ["Antigravity"]);
        assert_eq!(context_terms(Some("/a/Codex/"), Some("codex")), ["Codex"]);
    }

    #[test]
    fn inserts_at_the_caret_and_spaces_only_latin_neighbours() {
        let put = |draft: &str, at: usize, spoken: &str| {
            insert_transcript(draft, at..at, spoken, None).unwrap()
        };
        assert_eq!(put("run", 3, "tests").draft, "run tests");
        assert_eq!(put("run now", 3, "tests").draft, "run tests now");
        assert_eq!(put("帮我", 6, "测试").draft, "帮我测试");
        let replaced = insert_transcript("a old b", 2..5, "new", None).unwrap();
        assert_eq!((replaced.draft.as_str(), replaced.caret), ("a new b", 5));
    }

    #[test]
    fn grows_its_own_span_and_never_overwrites_an_edit() {
        let first = insert_transcript("go: ", 4..4, "one", None).unwrap();
        let grown = insert_transcript(&first.draft, 0..0, "one two", Some(&first.span)).unwrap();
        assert_eq!(grown.draft, "go: one two");
        assert_eq!(grown.caret, grown.draft.len());
        assert_eq!(
            insert_transcript("go: 1 two", 0..0, "x", Some(&grown.span)),
            None
        );
        assert_eq!(insert_transcript("中", 0..0, "x", Some(&grown.span)), None);
    }
}

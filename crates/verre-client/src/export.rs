//! A conversation as Markdown, ported from `apps/web/src/lib/exportThread.ts`.

use std::collections::HashSet;

use verre_proto::{ContentBlock, Item, ItemKind, ThreadSummary, ToolContent};

use crate::format::link_markdown;
use crate::timeline::{answer_markdown, is_narration, split_turns};

/// Process talk before the last step of a turn, once a later reply answers it.
fn skipped_narration(items: &[Item]) -> HashSet<&str> {
    let mut skipped = HashSet::new();
    let all: Vec<&Item> = items.iter().collect();
    for turn in split_turns(&all) {
        let turn = &items[turn];
        let last_reply = turn.iter().rposition(|item| {
            matches!(&item.kind, ItemKind::AgentMessage { text, .. } if !text.trim().is_empty())
        });
        let last_work = turn.iter().rposition(|item| {
            matches!(
                item.kind,
                ItemKind::Reasoning { .. } | ItemKind::ToolCall(_)
            )
        });
        let (Some(reply), Some(work)) = (last_reply, last_work) else {
            continue;
        };
        for item in &turn[..reply.min(work)] {
            if matches!(&item.kind, ItemKind::AgentMessage { text, .. } if is_narration(text)) {
                skipped.insert(item.id.as_str());
            }
        }
    }
    skipped
}

fn content_markdown(block: &ToolContent) -> String {
    match block {
        ToolContent::Text { text } => format!("~~~\n{text}\n~~~"),
        ToolContent::Link { uri, name } => link_markdown(uri, name.as_deref()),
        ToolContent::Image { .. } => "[image]".into(),
        ToolContent::Unsupported { kind, .. } => format!("[{kind}]"),
        _ => String::new(),
    }
}

pub fn markdown(summary: &ThreadSummary, items: &[Item], agent_name: &str) -> String {
    let skipped = skipped_narration(items);
    let mut out = format!("# {}\n\n", summary.label());
    let meta: Vec<&str> = [Some(agent_name), summary.cwd.as_deref()]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
    if !meta.is_empty() {
        out.push_str(&format!("> {}\n\n", meta.join(" · ")));
    }
    let mut sections: Vec<(bool, Vec<String>)> = Vec::new();
    let mut push = |user: bool, text: String| {
        let text = text.trim().to_owned();
        if text.is_empty() {
            return;
        }
        match sections.last_mut() {
            Some((role, parts)) if *role == user => parts.push(text),
            _ => sections.push((user, vec![text])),
        }
    };
    for item in items {
        match &item.kind {
            ItemKind::UserMessage { content } => {
                let parts: Vec<String> = content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Text { text } => {
                            Some(text.trim().to_owned()).filter(|t| !t.is_empty())
                        }
                        ContentBlock::Image { .. } => Some("[image]".into()),
                        ContentBlock::File { path, .. } => Some(format!("@{path}")),
                    })
                    .collect();
                push(true, parts.join("\n\n"));
            }
            ItemKind::AgentMessage { text, .. }
                if !skipped.contains(item.id.as_str()) && !text.trim().is_empty() =>
            {
                push(false, answer_markdown(text));
            }
            ItemKind::AgentContent { content } => {
                for block in content {
                    push(false, content_markdown(block));
                }
            }
            _ => {}
        }
    }
    for (user, parts) in sections {
        let heading = if user { "User" } else { agent_name };
        out.push_str(&format!("## {heading}\n\n{}\n\n", parts.join("\n\n")));
    }
    format!("{}\n", out.trim_end())
}

/// Whether there is anything worth copying.
pub fn has_conversation(items: &[Item]) -> bool {
    items.iter().any(|item| match &item.kind {
        ItemKind::UserMessage { .. } => true,
        ItemKind::AgentMessage { text, .. } => !text.trim().is_empty(),
        _ => false,
    })
}

pub fn file_name(title: &str) -> String {
    let mut cleaned = String::new();
    for c in title.trim().chars() {
        let bad = matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c < ' ';
        if bad {
            if !cleaned.ends_with('-') {
                cleaned.push('-');
            }
        } else if c.is_whitespace() {
            if !cleaned.ends_with(' ') {
                cleaned.push(' ');
            }
        } else {
            cleaned.push(c);
        }
    }
    let trimmed: String = cleaned
        .trim_matches(|c: char| c == '.' || c == '-' || c.is_whitespace())
        .chars()
        .take(80)
        .collect();
    let stem = trimmed
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let reserved = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.ends_with(|c: char| ('1'..='9').contains(&c)));
    let prefix = if reserved { "_" } else { "" };
    let name = if trimmed.is_empty() {
        "conversation"
    } else {
        &trimmed
    };
    format!("{prefix}{name}.md")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thread_state::tests::summary;
    use serde_json::json;

    #[test]
    fn writes_sections_and_safe_names() {
        let item = |value: serde_json::Value| -> Item { serde_json::from_value(value).unwrap() };
        let items = vec![
            item(
                json!({"id":"u","ordinal":1,"ts":null,"turnId":"t","type":"user_message","content":[{"type":"text","text":"hi"}]}),
            ),
            item(
                json!({"id":"a","ordinal":2,"ts":null,"turnId":"t","type":"agent_message","text":"plan","streaming":false}),
            ),
            item(
                json!({"id":"r","ordinal":3,"ts":null,"turnId":"t","type":"reasoning","text":"x","streaming":false}),
            ),
            item(
                json!({"id":"b","ordinal":4,"ts":null,"turnId":"t","type":"agent_message","text":"done","streaming":false}),
            ),
        ];
        let mut thread = summary("t");
        thread.title = "T".into();
        assert_eq!(
            markdown(&thread, &items, "Codex"),
            "# T\n\n> Codex\n\n## User\n\nhi\n\n## Codex\n\ndone\n"
        );
        assert_eq!(file_name("CON"), "_CON.md");
        assert_eq!(file_name(" a/b:c "), "a-b-c.md");
        assert_eq!(file_name("..."), "conversation.md");
    }

    #[test]
    fn a_turn_cut_short_keeps_what_the_agent_said() {
        let item = |value: serde_json::Value| -> Item { serde_json::from_value(value).unwrap() };
        let items = vec![
            item(
                json!({"id":"u","ordinal":1,"ts":null,"turnId":"t","type":"user_message","content":[{"type":"text","text":"hi"}]}),
            ),
            item(
                json!({"id":"a","ordinal":2,"ts":null,"turnId":"t","type":"agent_message","text":"found it","streaming":false}),
            ),
            item(
                json!({"id":"e","ordinal":3,"ts":null,"turnId":"t","type":"turn_end","stopReason":"cancelled","durationMs":null,"usage":null}),
            ),
        ];
        assert!(markdown(&summary("t"), &items, "Codex").contains("found it"));
    }
}

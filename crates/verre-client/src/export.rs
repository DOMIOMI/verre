//! A conversation as Markdown, ported from `apps/web/src/lib/exportThread.ts`.

use std::collections::HashSet;

use verre_proto::{ContentBlock, Item, ItemKind, ThreadSummary};

use crate::timeline::answer_markdown;

/// Narration before work is dropped only when a later answer exists in the same turn.
fn skipped_preambles(items: &[Item]) -> HashSet<&str> {
    let mut spans: Vec<Vec<&Item>> = Vec::new();
    let mut seen = HashSet::new();
    let mut current: Vec<&Item> = Vec::new();
    for item in items {
        match item.kind {
            ItemKind::UserMessage { .. } => {
                let opens = item.turn_id.as_deref().is_none_or(|id| !seen.contains(id));
                if let Some(id) = item.turn_id.as_deref() {
                    seen.insert(id);
                }
                if opens && !current.is_empty() {
                    spans.push(std::mem::take(&mut current));
                }
                current.push(item);
            }
            _ => {
                current.push(item);
                if matches!(item.kind, ItemKind::TurnEnd { .. }) {
                    spans.push(std::mem::take(&mut current));
                }
            }
        }
    }
    if !current.is_empty() {
        spans.push(current);
    }
    let mut skipped = HashSet::new();
    for span in spans {
        let mut last_message = None;
        let mut last_work = None;
        for (at, item) in span.iter().enumerate() {
            match &item.kind {
                ItemKind::AgentMessage { text, .. } if !text.trim().is_empty() => {
                    last_message = Some(at)
                }
                ItemKind::Reasoning { .. } | ItemKind::ToolCall(_) => last_work = Some(at),
                _ => {}
            }
        }
        for (at, item) in span.iter().enumerate() {
            if matches!(item.kind, ItemKind::AgentMessage { .. })
                && last_work.is_some_and(|w| at < w)
                && last_message.is_some_and(|m| at < m)
            {
                skipped.insert(item.id.as_str());
            }
        }
    }
    skipped
}

pub fn markdown(summary: &ThreadSummary, items: &[Item], agent_name: &str) -> String {
    let skipped = skipped_preambles(items);
    let mut out = format!("# {}\n\n", summary.title);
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
}

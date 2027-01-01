//! Drafts and their stored form, the same JSON the web client keeps, so either can read what the
//! other saved. Port of `apps/web/src/state/draftStorage.ts`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const MAX_DRAFTS: usize = 50;
pub const MAX_DRAFT_BYTES: usize = 262_144;
pub const MAX_DRAFTS_TOTAL_BYTES: usize = 1_048_576;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Attachment {
    /// Identifies this attachment within the running app.
    pub id: u64,
    pub mime_type: String,
    pub size: u64,
    /// The core's id for the image; missing until its upload is done.
    pub reference: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Draft {
    pub text: String,
    pub attachments: Vec<Attachment>,
    /// Paths picked from the `@` menu; only those still in the text are sent.
    pub mentioned: Vec<String>,
    /// Attached files shown as chips above the composer.
    pub files: Vec<String>,
}

impl Draft {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
            && self.attachments.is_empty()
            && self.mentioned.is_empty()
            && self.files.is_empty()
    }
}

/// One draft of two, the first above the second.
pub fn join(first: &Draft, second: &Draft) -> Draft {
    let text = [&first.text, &second.text]
        .into_iter()
        .filter(|part| !part.trim().is_empty())
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut mentioned = first.mentioned.clone();
    for path in &second.mentioned {
        if !mentioned.contains(path) {
            mentioned.push(path.clone());
        }
    }
    let mut files = first.files.clone();
    for path in &second.files {
        if !files.contains(path) {
            files.push(path.clone());
        }
    }
    Draft {
        text,
        attachments: first
            .attachments
            .iter()
            .chain(&second.attachments)
            .cloned()
            .collect(),
        mentioned,
        files,
    }
}

/// Whether `text` still names this file, not only a longer path that starts the same.
pub fn mentions_path(text: &str, path: &str) -> bool {
    let mention = format!("@{path}");
    text.match_indices(&mention).any(|(at, _)| {
        let rest = &text[at + mention.len()..];
        let next = rest.trim_start_matches('.').chars().next();
        let continues = next.is_some_and(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | '\\' | '~')
        }) || (path.chars().next_back().is_some_and(|c| !c.is_ascii())
            && rest.chars().next().is_some_and(char::is_alphanumeric));
        !continues
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredAttachment {
    #[serde(rename = "ref")]
    pub reference: String,
    pub mime_type: String,
    pub size: u64,
}

/// The receipt of a message that may have reached the core before a restart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendAttempt {
    pub id: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub restored: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredDraft {
    pub text: String,
    pub mentioned: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<SendAttempt>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<StoredAttachment>,
    /// Images that were not uploaded when the draft was saved, so they cannot come back.
    #[serde(skip_serializing_if = "is_zero")]
    pub images: usize,
    /// The folder of a thread that ends with Verre. Its draft moves to a new thread there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends_in: Option<String>,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

/// What of a draft outlives the app, or `None` when nothing of it would.
pub fn store(draft: Option<&Draft>, pending: Option<&SendAttempt>) -> Option<StoredDraft> {
    let draft = draft?;
    let attachments: Vec<_> = draft
        .attachments
        .iter()
        .filter_map(|attachment| {
            Some(StoredAttachment {
                reference: attachment.reference.clone()?,
                mime_type: attachment.mime_type.clone(),
                size: attachment.size,
            })
        })
        .collect();
    let files: Vec<String> = draft
        .files
        .iter()
        .filter(|path| !path.is_empty())
        .cloned()
        .collect();
    if draft.text.is_empty() && attachments.is_empty() && files.is_empty() {
        return None;
    }
    Some(StoredDraft {
        text: draft.text.clone(),
        mentioned: draft.mentioned.clone(),
        files,
        pending: pending.cloned(),
        images: draft.attachments.len() - attachments.len(),
        attachments,
        ends_in: None,
    })
}

/// Reads back a stored draft, leaving out whatever does not have the expected shape.
pub fn read(entry: &Value) -> Option<StoredDraft> {
    let entry = entry.as_object()?;
    let text = entry.get("text")?.as_str()?.to_owned();
    let attachments: Vec<StoredAttachment> = entry
        .get("attachments")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| serde_json::from_value(item.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    let files: Vec<String> = entry
        .get("files")
        .and_then(Value::as_array)
        .map(|paths| {
            paths
                .iter()
                .filter_map(|path| path.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if text.is_empty() && attachments.is_empty() && files.is_empty() {
        return None;
    }
    let mentioned = entry
        .get("mentioned")
        .and_then(Value::as_array)
        .map(|paths| {
            paths
                .iter()
                .filter_map(|path| path.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let pending = entry
        .get("pending")
        .and_then(|pending| serde_json::from_value(pending.clone()).ok());
    let images = entry
        .get("images")
        .and_then(Value::as_u64)
        .unwrap_or_default() as usize;
    Some(StoredDraft {
        text,
        mentioned,
        files,
        pending,
        attachments,
        images,
        ends_in: entry
            .get("endsIn")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

/// The UTF-8 size one entry adds to the stored JSON object.
pub fn entry_bytes(key: &str, value: &Value) -> usize {
    let size = |value: &Value| serde_json::to_vec(value).map_or(0, |bytes| bytes.len());
    size(&Value::String(key.to_owned())) + size(value) + 2
}

/// Keeps the most recent drafts (last in `entries`) that fit the count and size limits, in their
/// original order. A draft too large on its own is dropped rather than pushing others out.
pub fn keep_recent(entries: Vec<(String, Value)>) -> Map<String, Value> {
    let mut kept = Vec::new();
    let mut total = 2;
    for (key, value) in entries.into_iter().rev() {
        if kept.len() >= MAX_DRAFTS {
            break;
        }
        let bytes = entry_bytes(&key, &value);
        if bytes > MAX_DRAFT_BYTES || total + bytes > MAX_DRAFTS_TOTAL_BYTES {
            continue;
        }
        total += bytes;
        kept.push((key, value));
    }
    kept.into_iter().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entries(sizes: &[(&str, usize)]) -> Vec<(String, Value)> {
        sizes
            .iter()
            .map(|(key, size)| {
                (
                    key.to_string(),
                    json!({ "text": "x".repeat(*size), "mentioned": [] }),
                )
            })
            .collect()
    }

    fn keys(kept: &Map<String, Value>) -> Vec<&str> {
        kept.keys().map(String::as_str).collect()
    }

    #[test]
    fn keeps_small_drafts_in_their_order() {
        let kept = keep_recent(entries(&[("b", 1), ("a", 1)]));
        assert_eq!(keys(&kept), ["b", "a"]);
    }

    #[test]
    fn an_oversized_draft_does_not_push_out_the_others() {
        let kept = keep_recent(entries(&[("a", 1), ("big", MAX_DRAFT_BYTES), ("c", 1)]));
        assert_eq!(keys(&kept), ["a", "c"]);
    }

    #[test]
    fn keeps_a_long_paste_and_prefers_recent_ones_when_full() {
        assert_eq!(keys(&keep_recent(entries(&[("a", 70_000)]))), ["a"]);
        let sizes: Vec<_> = (0..6)
            .map(|n| (["0", "1", "2", "3", "4", "5"][n], 200_000))
            .collect();
        assert_eq!(
            keys(&keep_recent(entries(&sizes))),
            ["1", "2", "3", "4", "5"]
        );
    }

    #[test]
    fn keeps_at_most_the_newest_drafts_and_counts_utf8_bytes() {
        let many: Vec<_> = (0..60)
            .map(|n| (n.to_string(), json!({"text": "x"})))
            .collect();
        assert_eq!(keep_recent(many).len(), MAX_DRAFTS);
        let wide = vec![("a".to_string(), json!({"text": "字".repeat(100_000)}))];
        assert!(keep_recent(wide).is_empty());
    }

    #[test]
    fn keeps_uploaded_images_and_counts_the_others() {
        let draft = Draft {
            text: String::new(),
            attachments: vec![
                Attachment {
                    id: 1,
                    mime_type: "image/png".into(),
                    size: 3,
                    reference: Some("r".into()),
                },
                Attachment {
                    id: 2,
                    mime_type: "image/png".into(),
                    size: 3,
                    reference: None,
                },
            ],
            mentioned: Vec::new(),
            files: Vec::new(),
        };
        let stored = store(Some(&draft), None).unwrap();
        assert_eq!(stored.images, 1);
        assert_eq!(
            serde_json::to_value(&stored).unwrap(),
            json!({"text": "", "mentioned": [], "attachments": [{"ref": "r", "mimeType": "image/png", "size": 3}], "images": 1})
        );
    }

    #[test]
    fn reads_older_drafts_and_ignores_malformed_ones() {
        let old = read(&json!({"text": "hi", "mentioned": ["a", 1], "attachments": [{"ref": 1}]}))
            .unwrap();
        assert_eq!(old.mentioned, ["a"]);
        assert!(old.attachments.is_empty());
        assert!(read(&json!({"text": ""})).is_none());
        assert!(read(&json!({"mentioned": []})).is_none());
        assert!(read(&json!(null)).is_none());
    }

    #[test]
    fn joins_a_returned_message_above_what_was_typed_since() {
        let first = Draft {
            text: "sent".into(),
            mentioned: vec!["a".into()],
            ..Draft::default()
        };
        let second = Draft {
            text: "typed".into(),
            mentioned: vec!["a".into(), "b".into()],
            ..Draft::default()
        };
        let joined = join(&first, &second);
        assert_eq!(joined.text, "sent\n\ntyped");
        assert_eq!(joined.mentioned, ["a", "b"]);
        assert_eq!(join(&first, &Draft::default()).text, "sent");
    }

    #[test]
    fn a_longer_path_does_not_mention_a_shorter_one() {
        for (text, path, mentioned) in [
            ("see @src/a.ts now", "src/a.ts", true),
            ("see @src/a.ts.", "src/a.ts", true),
            ("see @src/a.tsx", "src/a.ts", false),
            ("see @src/a.ts.map", "src/a.ts", false),
            ("see @src/lib/x", "src", false),
            ("@src/a.tsx and @src/a.ts", "src/a.ts", true),
            ("看@文档，然后", "文档", true),
        ] {
            assert_eq!(mentions_path(text, path), mentioned, "{path} in {text}");
        }
    }
}

//! Tool calls as a client shows them before the user opens one. A timeline page carries these, so
//! its size follows what is on screen instead of what the tools printed.

use std::collections::HashMap;

use serde_json::Value;
use verre_proto::*;

/// A body up to this size travels with its item: asking for it later would cost more.
pub(crate) const INLINE_TOOL_BYTES: usize = 1024;
/// More of a subagent's last step than one row can show.
const ACTIVITY_CHARS: usize = 200;
/// Above this many cells the client shows a whole-file replacement instead of a line diff.
const MAX_DIFF_CELLS: usize = 4_000_000;

/// Which tool bodies travel before the user opens a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bodies {
    All,
    /// Those of calls that can still change, for clients that show them without asking.
    Running,
    None,
}

pub(crate) fn collapses(tool: &ToolCall, body_bytes: usize, bodies: Bodies) -> bool {
    body_bytes > INLINE_TOOL_BYTES
        && match bodies {
            Bodies::All => false,
            Bodies::Running => matches!(
                tool.status,
                ToolStatus::Completed | ToolStatus::Failed | ToolStatus::Cancelled
            ),
            Bodies::None => true,
        }
}

pub(crate) fn collapse(tool: &mut ToolCall) {
    tool.content = vec![omitted(tool)];
    tool.input = None;
    tool.output = None;
}

/// The collapsed form of a call, without copying the body it leaves out.
pub(crate) fn collapsed(tool: &ToolCall) -> ToolCall {
    ToolCall {
        call_id: tool.call_id.clone(),
        kind: tool.kind,
        name: tool.name.clone(),
        title: tool.title.clone(),
        status: tool.status,
        input: None,
        output: None,
        content: vec![omitted(tool)],
        locations: tool.locations.clone(),
        child_thread_ids: tool.child_thread_ids.clone(),
    }
}

fn omitted(tool: &ToolCall) -> ToolContent {
    let files = tool
        .content
        .iter()
        .filter_map(|block| match block {
            ToolContent::Diff {
                path,
                old_text,
                new_text,
                unified,
            } => {
                let (additions, deletions) = line_counts(
                    old_text.as_deref(),
                    new_text.as_deref().unwrap_or_default(),
                    unified.as_deref(),
                );
                Some(ToolFileStats {
                    path: path.clone(),
                    additions,
                    deletions,
                })
            }
            _ => None,
        })
        .collect();
    let exit_code = tool.content.iter().find_map(|block| match block {
        ToolContent::Terminal { exit_code, .. } => *exit_code,
        _ => None,
    });
    let steps = tool
        .output
        .as_ref()
        .and_then(|output| output.get("subagentItems"))
        .and_then(|items| items.as_array())
        .filter(|items| !items.is_empty());
    ToolContent::Omitted {
        files,
        exit_code,
        subagent: steps.is_some(),
        activity: steps
            .filter(|_| tool.status == ToolStatus::InProgress)
            .and_then(|steps| activity(steps)),
    }
}

/// What the clients' `subagentActivity` shows for these steps.
fn activity(steps: &[Value]) -> Option<String> {
    steps.iter().rev().find_map(|step| {
        let kind = step.get("kind")?;
        let text = match kind.get("type")?.as_str()? {
            "tool_call" => kind.get("title")?.as_str()?,
            "agent_message" | "reasoning" => kind.get("text")?.as_str()?.trim(),
            _ => return None,
        };
        let line = text.lines().next().unwrap_or_default().trim_end();
        (!line.is_empty()).then(|| line.chars().take(ACTIVITY_CHARS).collect())
    })
}

/// Counts what `diffLines.ts` shows, so a row reads the same before and after its
/// body arrives.
fn line_counts(old: Option<&str>, new: &str, unified: Option<&str>) -> (u32, u32) {
    if let Some(unified) = unified.filter(|text| !text.is_empty()) {
        if !unified.split('\n').any(|line| line.starts_with("@@")) {
            return (unified.split('\n').count() as u32, 0);
        }
        let mut counts = (0, 0);
        let mut in_hunk = false;
        for line in unified.split('\n') {
            if line.starts_with("@@") {
                in_hunk = true;
            } else if line.starts_with("diff --git") {
                in_hunk = false;
            }
            if !in_hunk && (line.starts_with("--- ") || line.starts_with("+++ ")) {
                continue;
            }
            match line.as_bytes().first() {
                Some(b'+') => counts.0 += 1,
                Some(b'-') => counts.1 += 1,
                _ => {}
            }
        }
        return counts;
    }
    let new: Vec<_> = new.split('\n').collect();
    let Some(old) = old else {
        return (new.len() as u32, 0);
    };
    let old: Vec<_> = old.split('\n').collect();
    let kept = if old.len() * new.len() > MAX_DIFF_CELLS {
        0
    } else {
        common_lines(&old, &new)
    };
    ((new.len() - kept) as u32, (old.len() - kept) as u32)
}

/// Length of the longest common subsequence.
fn common_lines(old: &[&str], new: &[&str]) -> usize {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[head..], &new[head..]);
    let tail = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old, new) = (&old[..old.len() - tail], &new[..new.len() - tail]);
    let mut ids = HashMap::new();
    let mut intern = |line| {
        let next = ids.len();
        *ids.entry(line).or_insert(next)
    };
    let old: Vec<_> = old.iter().map(|line| intern(*line)).collect();
    let new: Vec<_> = new.iter().map(|line| intern(*line)).collect();
    let mut row = vec![0usize; new.len() + 1];
    for line in &old {
        let mut diagonal = 0;
        for (index, other) in new.iter().enumerate() {
            let above = row[index + 1];
            row[index + 1] = if line == other {
                diagonal + 1
            } else {
                above.max(row[index])
            };
            diagonal = above;
        }
    }
    head + tail + row[new.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQL_COMMENTS: &str = "diff --git a/f b/f\nindex 1..2 100644\n--- a/f\n+++ b/f\n\
        @@ -1,2 +1,2 @@\n--- old note\n+-- new note\n ctx\n\
        @@ -9 +9 @@\n--- i;\n+++ i;\n";

    #[test]
    fn counts_match_what_the_client_draws() {
        assert_eq!(line_counts(Some("a\nb\nc"), "a\nx\nc\nd", None), (2, 1));
        assert_eq!(
            line_counts(Some("a\nb\nc\nd"), "b\nd\na\nc", None),
            (2, 2),
            "a reordered file keeps its longest common run"
        );
        assert_eq!(line_counts(Some("same"), "same", None), (0, 0));
        assert_eq!(line_counts(None, "one\ntwo", None), (2, 0));
        assert_eq!(line_counts(Some("old"), "", Some("+x\ny")), (2, 0));
        assert_eq!(
            line_counts(
                None,
                "",
                Some("--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n ctx\n-old\n+new\n+more")
            ),
            (2, 1)
        );
        assert_eq!(
            line_counts(None, "", Some(SQL_COMMENTS)),
            (2, 2),
            "a changed line that begins with -- or ++ is not a file header"
        );
        let long = "line\n".repeat(2500);
        assert_eq!(line_counts(Some(&long), &long, None), (2501, 2501));
    }

    #[test]
    fn a_collapsed_call_keeps_what_its_row_shows() {
        let mut tool = ToolCall {
            call_id: "c".into(),
            kind: ToolKind::Execute,
            name: Some("Bash".into()),
            title: "cargo test".into(),
            status: ToolStatus::Failed,
            input: Some(serde_json::json!({ "command": "cargo test" })),
            output: Some(serde_json::json!({ "subagentItems": [{ "id": "s" }] })),
            content: vec![
                ToolContent::Terminal {
                    command: None,
                    cwd: None,
                    output: "failed".into(),
                    exit_code: Some(101),
                },
                ToolContent::Diff {
                    path: "src/lib.rs".into(),
                    old_text: Some("a".into()),
                    new_text: Some("b".into()),
                    unified: None,
                },
            ],
            locations: Vec::new(),
            child_thread_ids: vec!["codex:child".into()],
        };
        for bodies in [Bodies::Running, Bodies::None] {
            assert!(!collapses(&tool, INLINE_TOOL_BYTES, bodies));
            assert!(collapses(&tool, INLINE_TOOL_BYTES + 1, bodies));
        }
        assert!(!collapses(&tool, usize::MAX, Bodies::All));
        let short = collapsed(&tool);
        collapse(&mut tool);
        assert_eq!(short, tool);
        assert_eq!((&tool.input, &tool.output), (&None, &None));
        assert_eq!(tool.child_thread_ids, ["codex:child"]);
        assert_eq!(
            tool.content,
            [ToolContent::Omitted {
                files: vec![ToolFileStats {
                    path: "src/lib.rs".into(),
                    additions: 1,
                    deletions: 1,
                }],
                exit_code: Some(101),
                subagent: true,
                activity: None,
            }]
        );
        tool.status = ToolStatus::InProgress;
        assert!(!collapses(&tool, usize::MAX, Bodies::Running));
        assert!(collapses(&tool, usize::MAX, Bodies::None));
    }

    #[test]
    fn a_running_subagent_says_what_it_did_last() {
        let step = |kind: Value| serde_json::json!({ "id": "s", "kind": kind });
        let call = step(serde_json::json!({ "type": "tool_call", "title": "cargo test\n--all" }));
        let reply = step(serde_json::json!({ "type": "agent_message", "text": "\n Done \nmore" }));
        let blank = step(serde_json::json!({ "type": "reasoning", "text": " " }));
        let notice = step(serde_json::json!({ "type": "notice", "text": "x" }));
        let last = |steps: &[&Value]| {
            activity(&steps.iter().map(|&step| step.clone()).collect::<Vec<_>>())
        };
        assert_eq!(last(&[&reply, &call]).as_deref(), Some("cargo test"));
        assert_eq!(
            last(&[&call, &reply, &blank, &notice]).as_deref(),
            Some("Done")
        );
        assert_eq!(last(&[&blank]), None);
        let long = step(serde_json::json!({ "type": "tool_call", "title": "字".repeat(500) }));
        assert_eq!(last(&[&long]).unwrap().chars().count(), ACTIVITY_CHARS);
    }
}

//! The turns of a thread and where the reader is among them, ported from
//! `apps/web/src/components/chat/TurnRail.tsx`.

use verre_proto::{
    excerpt::{self, PREVIEW},
    rpc::ThreadTurn,
    ContentBlock, Item, ItemKind,
};

/// Text on one line, cut with "…".
fn preview<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    let mut out = String::new();
    let mut length = 0;
    for word in parts.flat_map(str::split_whitespace) {
        if length > 0 {
            out.push(' ');
            length += 1;
        }
        out.push_str(word);
        length += word.chars().count();
        if length > PREVIEW {
            let cut = out
                .char_indices()
                .nth(PREVIEW)
                .map_or(out.len(), |(i, _)| i);
            out.truncate(cut);
            out.push('…');
            break;
        }
    }
    out
}

fn loaded(items: &[Item]) -> Vec<ThreadTurn> {
    let mut turns: Vec<ThreadTurn> = Vec::new();
    let mut reply: Option<&str> = None;
    for item in items {
        match &item.kind {
            ItemKind::UserMessage { content } => {
                if let (Some(turn), Some(text)) = (turns.last_mut(), reply.take()) {
                    turn.reply = Some(excerpt::reply_preview(text));
                }
                let text = content.iter().filter_map(|block| match block {
                    ContentBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                });
                turns.push(ThreadTurn {
                    item_id: item.id.clone(),
                    ordinal: item.ordinal,
                    prompt: preview(text),
                    reply: None,
                });
            }
            // Only the last answer of a turn is kept, so earlier ones are never cut.
            ItemKind::AgentMessage { text, .. } if !text.trim().is_empty() => reply = Some(text),
            _ => {}
        }
    }
    if let (Some(turn), Some(text)) = (turns.last_mut(), reply) {
        turn.reply = Some(excerpt::reply_preview(text));
    }
    turns
}

/// Every how many turns the rail draws a strip, so strips stay apart on a rail `height` tall.
pub fn strip_stride(count: usize, height: f32) -> usize {
    const APART: f32 = 5.;
    ((count.saturating_sub(1) as f32 * APART / height.max(1.)).ceil() as usize).max(1)
}

/// Every turn: the loaded items, plus the core's directory for history before them.
pub fn thread_turns(older: &[ThreadTurn], items: &[Item]) -> Vec<ThreadTurn> {
    let start = items.first().map_or(u64::MAX, |item| item.ordinal);
    let mut turns: Vec<ThreadTurn> = older
        .iter()
        .filter(|turn| turn.ordinal < start)
        .cloned()
        .collect();
    turns.extend(loaded(items));
    turns
}

/// Which turns the viewport shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnView {
    /// The first prompt in view, else the turn being read; -1 above the first prompt. Previous
    /// and next step from here.
    pub current: isize,
    /// The turns with any part in view.
    pub shown: Option<(usize, usize)>,
}

/// `top` and `bottom` are the ordinals of the first and last rows in view.
pub fn turn_view(turns: &[ThreadTurn], top: u64, bottom: u64) -> Option<TurnView> {
    if turns.is_empty() {
        return None;
    }
    // Turns are in ordinal order, so those in view are a run found without scanning all.
    let after = turns.partition_point(|turn| turn.ordinal <= bottom);
    let first = turns
        .partition_point(|turn| turn.ordinal <= top)
        .saturating_sub(1);
    let shown = (after > first).then(|| (first, after - 1));
    let below = turns.partition_point(|turn| turn.ordinal < top);
    let current = if below == turns.len() {
        turns.len() as isize - 1
    } else if turns[below].ordinal <= bottom {
        below as isize
    } else {
        below as isize - 1
    };
    Some(TurnView { current, shown })
}

/// The turn previous (-1) or next (1) leads to.
pub fn step_target(
    turns: &[ThreadTurn],
    view: Option<TurnView>,
    delta: isize,
    at_end: bool,
) -> Option<&ThreadTurn> {
    let view = view?;
    if delta > 0 && at_end {
        return None;
    }
    turns.get(usize::try_from(view.current + delta).ok()?)
}

/// The turn a height on the rail points at; `ratio` runs from its top to its bottom.
pub fn index_at(ratio: f32, count: usize) -> usize {
    (ratio.clamp(0., 1.) * count.saturating_sub(1) as f32).round() as usize
}

/// The share of its full width a strip has, `distance` from the hovered one.
pub fn strip_scale(distance: Option<usize>) -> f32 {
    match distance {
        Some(0) => 1.,
        Some(1) => 0.667,
        Some(2) => 0.417,
        _ => 0.333,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn item(value: serde_json::Value) -> Item {
        serde_json::from_value(value).unwrap()
    }

    fn user(id: &str, ordinal: u64, text: &str) -> Item {
        item(json!({"id": id, "ordinal": ordinal, "type": "user_message",
            "content": [{"type": "text", "text": text}]}))
    }

    fn agent(id: &str, ordinal: u64, text: &str) -> Item {
        item(
            json!({"id": id, "ordinal": ordinal, "type": "agent_message", "text": text,
            "streaming": false}),
        )
    }

    fn turn(ordinal: u64) -> ThreadTurn {
        ThreadTurn {
            item_id: ordinal.to_string(),
            ordinal,
            prompt: String::new(),
            reply: None,
        }
    }

    #[test]
    fn turns_join_older_history_with_the_loaded_messages() {
        let long = "word ".repeat(50);
        let items = [
            agent("a0", 4, "before any prompt"),
            user("u1", 5, "  first\n\nprompt "),
            agent("a1", 6, "narration"),
            agent("a2", 7, "final  answer"),
            agent("a3", 8, "   "),
            user("u2", 9, &long),
        ];
        let older = [turn(1), turn(5)];
        let turns = thread_turns(&older, &items);
        assert_eq!(
            turns.iter().map(|t| t.ordinal).collect::<Vec<_>>(),
            [1, 5, 9]
        );
        assert_eq!(turns[1].prompt, "first prompt");
        assert_eq!(turns[1].reply.as_deref(), Some("final answer"));
        assert_eq!(turns[2].prompt.chars().count(), PREVIEW + 1);
        assert!(turns[2].prompt.ends_with('…'));
        assert_eq!(turns[2].reply, None);
    }

    #[test]
    fn the_view_names_the_turns_in_sight_and_the_current_one() {
        let turns = [turn(10), turn(20), turn(30)];
        let view = |top, bottom| turn_view(&turns, top, bottom).unwrap();
        assert_eq!(
            view(1, 5),
            TurnView {
                current: -1,
                shown: None
            }
        );
        assert_eq!(
            view(1, 25),
            TurnView {
                current: 0,
                shown: Some((0, 1))
            }
        );
        // Reading the middle of a turn: no prompt in view.
        assert_eq!(
            view(22, 25),
            TurnView {
                current: 1,
                shown: Some((1, 1))
            }
        );
        assert_eq!(
            view(20, 40),
            TurnView {
                current: 1,
                shown: Some((1, 2))
            }
        );
        assert_eq!(
            view(35, 40),
            TurnView {
                current: 2,
                shown: Some((2, 2))
            }
        );
        assert_eq!(turn_view(&[], 0, 1), None);
    }

    #[test]
    fn stepping_stops_at_the_ends() {
        let turns = [turn(10), turn(20)];
        let above = turn_view(&turns, 0, 5);
        assert_eq!(step_target(&turns, above, 1, false), Some(&turns[0]));
        assert_eq!(step_target(&turns, above, -1, false), None);
        let last = turn_view(&turns, 20, 25);
        assert_eq!(step_target(&turns, last, -1, false), Some(&turns[0]));
        assert_eq!(step_target(&turns, last, 1, false), None);
        let first = turn_view(&turns, 10, 15);
        assert_eq!(step_target(&turns, first, 1, true), None);
        assert_eq!(step_target(&turns, None, 1, false), None);
        assert_eq!(index_at(0.6, 3), 1);
        assert_eq!(index_at(2.0, 3), 2);
        assert_eq!(strip_scale(Some(1)), 0.667);
    }
}

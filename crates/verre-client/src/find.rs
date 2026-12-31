//! Find in thread, ported from `apps/web/src/components/chat/threadFind.tsx`. The core says
//! which messages match and how often; the view marks the matches in the text it renders.

use std::ops::Range;

use markdown::mdast::Node;
use verre_proto::{rpc::ThreadFindMatch, ToolCall};

use crate::{math, timeline};

/// Longest selection that seeds the search box, in UTF-16 units as the web counts.
const PREFILL: usize = 200;
/// How much of a step's title is sure to be in view in its one line.
const TITLE: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    pub item_id: String,
    pub ordinal: u64,
    /// Index among this message's matches.
    pub occurrence: usize,
}

pub fn occurrences(matches: &[ThreadFindMatch]) -> Vec<Occurrence> {
    matches
        .iter()
        .flat_map(|found| {
            (0..found.count as usize).map(|occurrence| Occurrence {
                item_id: found.item_id.clone(),
                ordinal: found.ordinal,
                occurrence,
            })
        })
        .collect()
}

/// Where a new search starts: the target message, else the first match at or below the reading
/// position, else the last one.
pub fn start_index(
    occurrences: &[Occurrence],
    target: Option<&str>,
    reading_ordinal: u64,
) -> usize {
    target
        .and_then(|target| occurrences.iter().position(|o| o.item_id == target))
        .or_else(|| {
            occurrences
                .iter()
                .position(|o| o.ordinal >= reading_ordinal)
        })
        .unwrap_or_else(|| occurrences.len().saturating_sub(1))
}

/// The match `delta` steps from `active`, wrapping.
pub fn step(active: usize, delta: isize, total: usize) -> usize {
    if total == 0 {
        return 0;
    }
    (active as isize + delta).rem_euclid(total as isize) as usize
}

/// The selection as a search query, when it is one short line.
pub fn prefill(selection: &str) -> Option<&str> {
    let selected = selection.trim();
    (!selected.is_empty()
        && selected.encode_utf16().count() <= PREFILL
        && !selected.contains(['\r', '\n']))
    .then_some(selected)
}

/// Whether a step's own line shows a match, or it has to be opened for one.
pub fn in_title(call: &ToolCall, query: &str) -> bool {
    let title: String = timeline::tool_title(call).chars().take(TITLE).collect();
    !ranges(&title, query).is_empty()
}

/// The first unit of a character's lowercase, so `İ` folds to the `i` the core's match found.
fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Byte ranges of every non-overlapping, case-insensitive match of `query` in `text`. A query of
/// only spaces matches nothing.
pub fn ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    let needle: Vec<char> = query.chars().map(fold).collect();
    if query.trim().is_empty() {
        return Vec::new();
    }
    let hay: Vec<(usize, char)> = text.char_indices().map(|(at, c)| (at, fold(c))).collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at + needle.len() <= hay.len() {
        if hay[at..at + needle.len()]
            .iter()
            .map(|(_, c)| c)
            .eq(needle.iter())
        {
            let start = hay[at].0;
            at += needle.len();
            let end = hay.get(at).map_or(text.len(), |(byte, _)| *byte);
            found.push(start..end);
        } else {
            at += 1;
        }
    }
    found
}

/// Source ranges of the formulas, diagrams and pictures in a message's Markdown, which are drawn rather
/// than written. The core does not count matches in them.
pub fn drawn(source: &str) -> Vec<Range<usize>> {
    fn walk(node: &Node, out: &mut Vec<Range<usize>>) {
        let drawn = match node {
            Node::InlineMath(_) | Node::Math(_) | Node::Image(_) | Node::ImageReference(_) => true,
            Node::InlineCode(code) => crate::outline::list_mark(&code.value).is_some(),
            Node::Code(code) => code.lang.as_deref().is_some_and(|lang| {
                math::is_math_lang(lang) || lang.eq_ignore_ascii_case("mermaid")
            }),
            _ => false,
        };
        match node.position().filter(|_| drawn) {
            Some(at) => out.push(at.start.offset..at.end.offset),
            None => node
                .children()
                .into_iter()
                .flatten()
                .for_each(|child| walk(child, out)),
        }
    }
    let mut out = Vec::new();
    if let Some(tree) = crate::outline::parse(source) {
        walk(&tree, &mut out);
    }
    out
}

/// The [`ranges`] of `query` that touch none of `hidden`.
pub fn ranges_outside(text: &str, query: &str, hidden: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut found = ranges(text, query);
    found.retain(|m| !hidden.iter().any(|h| m.start < h.end && h.start < m.end));
    found
}

/// The shortest prefix of the source rendering past `offset` of the rendered text, which locates
/// that character in the source. `rendered_end` gives how far the rendering of a prefix reaches.
pub fn source_offset(
    source: &str,
    offset: usize,
    rendered_end: impl Fn(usize) -> Option<usize>,
) -> Option<usize> {
    let ends: Vec<usize> = source
        .char_indices()
        .map(|(at, c)| at + c.len_utf8())
        .collect();
    let found = ends.partition_point(|&end| rendered_end(end).is_none_or(|r| r <= offset));
    let end = *ends.get(found)?;
    source[..end].char_indices().next_back().map(|(at, _)| at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(item: &str, ordinal: u64, count: u32) -> ThreadFindMatch {
        ThreadFindMatch {
            item_id: item.into(),
            ordinal,
            count,
        }
    }

    #[test]
    fn a_search_starts_at_the_target_else_below_the_reader_else_at_the_end() {
        let all = occurrences(&[found("a", 1, 2), found("b", 5, 1), found("c", 9, 2)]);
        assert_eq!(all.len(), 5);
        assert_eq!(all[4].occurrence, 1);
        assert_eq!(start_index(&all, Some("c"), 0), 3);
        assert_eq!(start_index(&all, Some("gone"), 2), 2);
        assert_eq!(start_index(&all, None, 2), 2);
        assert_eq!(start_index(&all, None, 100), 4);
        assert_eq!(start_index(&[], None, 0), 0);
        assert_eq!(step(0, -1, 5), 4);
        assert_eq!(step(4, 1, 5), 0);
        assert_eq!(step(0, 1, 0), 0);
    }

    #[test]
    fn matches_ignore_case_without_overlapping_and_keep_byte_offsets() {
        assert_eq!(ranges("aAaa", "aa"), [0..2, 2..4]);
        assert_eq!(ranges("x İstanbul", "istanbul"), vec![2..11]);
        assert_eq!(ranges("中文 English 中文", "中文"), [0..6, 15..21]);
        assert_eq!(ranges("a b", "  "), Vec::<Range<usize>>::new());
        assert_eq!(ranges("a b", " "), Vec::<Range<usize>>::new());
        assert_eq!(ranges("short", "longer text"), Vec::<Range<usize>>::new());
    }

    #[test]
    fn formulas_and_diagrams_are_not_searched() {
        let shown = crate::markdown::display(
            "x $x^2$ `$x$` \\(x\\)\n\n$$\nx\n$$\n\n```mermaid\nx --> x\n```\n\n```math\nx\n```\n\n- x",
            true,
            crate::markdown::Files::Off,
        );
        let hidden = drawn(&shown);
        assert_eq!(hidden.len(), 5, "{shown:?} {hidden:?}");
        let kept: Vec<usize> = ranges_outside(&shown, "x", &hidden)
            .iter()
            .map(|found| found.start)
            .collect();
        assert_eq!(kept.len(), 3, "{shown:?}");
    }

    #[test]
    fn matches_stay_between_formulas_as_the_core_counts_them() {
        let search = |source: &str, query: &str| {
            let shown = crate::markdown::display(source, true, crate::markdown::Files::Off);
            let hidden = drawn(&shown);
            (hidden.len(), ranges_outside(&shown, query, &hidden).len())
        };
        // No match runs across a formula.
        assert_eq!(search("其中$x$是变量", "中是"), (1, 0));
        // A block formula in a nested list item is drawn, blank lines and all.
        assert_eq!(
            search(
                "1. step\n   - sub:\n\n     $$\n     q\n\n     q\n     $$",
                "q"
            ),
            (1, 0)
        );
        // Table cells and URLs show their dollars as written.
        assert_eq!(
            search("| a | b |\n|---|---|\n| total $u | v$ end |", "$"),
            (0, 2)
        );
        assert_eq!(search("see http://x.test/$a$ now", "now"), (0, 1));
    }

    #[test]
    fn a_selection_seeds_the_search_only_when_it_is_one_short_line() {
        assert_eq!(prefill("  word  "), Some("word"));
        assert_eq!(prefill("two\nlines"), None);
        assert_eq!(prefill(&"x".repeat(200)), Some("x".repeat(200).as_str()));
        assert_eq!(prefill(&"x".repeat(201)), None);
        assert_eq!(prefill("   "), None);
    }

    #[test]
    fn a_rendered_offset_maps_back_to_its_source_character() {
        // "**bold** é" renders "bold é": the stars render nothing.
        let source = "**bold** é";
        let rendered = "bold é";
        let end = |k: usize| {
            let prefix: String = source[..k].chars().filter(|c| *c != '*').collect();
            (!prefix.is_empty()).then_some(prefix.len())
        };
        assert_eq!(source_offset(source, 0, end), Some(2));
        let e = rendered.find('é').unwrap();
        assert_eq!(source_offset(source, e, end), Some(9));
        assert_eq!(source_offset(source, rendered.len(), end), None);
    }
}

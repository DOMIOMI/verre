//! The line diff of an edit that arrives as two texts. The core counts with it and the clients
//! draw with it, so a call reads the same before and after its body arrives.
//! `apps/web/src/components/chat/diffLines.ts` is the same algorithm.

use std::collections::HashMap;
use std::ops::Range;

/// Above this many cells a stretch is split at lines both sides hold once.
const WHOLE_CELLS: usize = 4_000_000;
/// The same for what lies between two such lines, of which a large text has many.
const PART_CELLS: usize = 250_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// A line both sides have, by its place in the old text.
    Keep(usize),
    Delete(usize),
    Insert(usize),
}

/// The lines of `text`; the newline that ends the last one starts no further line.
pub fn split_lines(text: &str) -> Vec<&str> {
    match text.strip_suffix('\n') {
        Some(text) => text.split('\n').collect(),
        None if text.is_empty() => Vec::new(),
        None => text.split('\n').collect(),
    }
}

/// The edits that turn `old` into `new`, in reading order.
pub fn line_edits(old: &[&str], new: &[&str]) -> Vec<Edit> {
    let mut ids = HashMap::new();
    let mut intern = |line| {
        let next = ids.len() as u32;
        *ids.entry(line).or_insert(next)
    };
    let mut diff = Differ {
        old: old.iter().map(|line| intern(*line)).collect(),
        new: new.iter().map(|line| intern(*line)).collect(),
        edits: Vec::with_capacity(old.len().max(new.len())),
    };
    diff.compare(0..old.len(), 0..new.len(), WHOLE_CELLS);
    diff.edits
}

/// Whether two texts of the same lines differ in the newline that ends them.
pub fn only_ending_differs(old: &str, new: &str) -> bool {
    !old.is_empty()
        && !new.is_empty()
        && old != new
        && old.strip_suffix('\n').unwrap_or(old) == new.strip_suffix('\n').unwrap_or(new)
}

/// Added and removed lines between two texts.
pub fn text_counts(old: &str, new: &str) -> (u32, u32) {
    if only_ending_differs(old, new) {
        // Drawn as the last line replaced by itself.
        return (1, 1);
    }
    count_edits(&line_edits(&split_lines(old), &split_lines(new)))
}

/// Added and removed lines.
pub fn count_edits(edits: &[Edit]) -> (u32, u32) {
    edits
        .iter()
        .fold((0, 0), |(added, removed), edit| match edit {
            Edit::Insert(_) => (added + 1, removed),
            Edit::Delete(_) => (added, removed + 1),
            Edit::Keep(_) => (added, removed),
        })
}

struct Differ {
    old: Vec<u32>,
    new: Vec<u32>,
    edits: Vec<Edit>,
}

impl Differ {
    fn compare(&mut self, mut old: Range<usize>, mut new: Range<usize>, limit: usize) {
        while !old.is_empty() && !new.is_empty() && self.old[old.start] == self.new[new.start] {
            self.edits.push(Edit::Keep(old.start));
            old.start += 1;
            new.start += 1;
        }
        let end = old.end;
        while !old.is_empty() && !new.is_empty() && self.old[old.end - 1] == self.new[new.end - 1] {
            old.end -= 1;
            new.end -= 1;
        }
        if old.is_empty() || new.is_empty() {
            self.replace(old.clone(), new);
        } else if old.len() * new.len() <= limit {
            self.table(old.clone(), new);
        } else {
            self.split(old.clone(), new);
        }
        self.edits.extend((old.end..end).map(Edit::Keep));
    }

    fn replace(&mut self, old: Range<usize>, new: Range<usize>) {
        self.edits.extend(old.map(Edit::Delete));
        self.edits.extend(new.map(Edit::Insert));
    }

    /// The longest common subsequence, exactly.
    fn table(&mut self, old: Range<usize>, new: Range<usize>) {
        let width = new.len() + 1;
        let mut table = vec![0u16; (old.len() + 1) * width];
        for i in (0..old.len()).rev() {
            let line = self.old[old.start + i];
            for j in (0..new.len()).rev() {
                table[i * width + j] = if line == self.new[new.start + j] {
                    table[(i + 1) * width + j + 1] + 1
                } else {
                    table[(i + 1) * width + j].max(table[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < old.len() && j < new.len() {
            if self.old[old.start + i] == self.new[new.start + j] {
                self.edits.push(Edit::Keep(old.start + i));
                i += 1;
                j += 1;
            } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
                self.edits.push(Edit::Delete(old.start + i));
                i += 1;
            } else {
                self.edits.push(Edit::Insert(new.start + j));
                j += 1;
            }
        }
        self.replace(old.start + i..old.end, new.start + j..new.end);
    }

    /// Compares what lies between the lines each side holds once, in the longest order they
    /// share. Without such a line the stretch counts as rewritten.
    fn split(&mut self, old: Range<usize>, new: Range<usize>) {
        // Per line: how often each side has it, and where.
        let mut seen: HashMap<u32, (u32, u32, usize)> = HashMap::new();
        for at in new.clone() {
            let entry = seen.entry(self.new[at]).or_default();
            entry.1 += 1;
            entry.2 = at;
        }
        for at in old.clone() {
            seen.entry(self.old[at]).or_default().0 += 1;
        }
        let shared: Vec<(usize, usize)> = old
            .clone()
            .filter_map(|at| match seen[&self.old[at]] {
                (1, 1, other) => Some((at, other)),
                _ => None,
            })
            .collect();
        // Longest increasing run of places in the new text.
        let mut tails: Vec<usize> = Vec::new();
        let mut before = vec![usize::MAX; shared.len()];
        for (index, &(_, place)) in shared.iter().enumerate() {
            let at = tails.partition_point(|&tail| shared[tail].1 < place);
            if at > 0 {
                before[index] = tails[at - 1];
            }
            if at == tails.len() {
                tails.push(index);
            } else {
                tails[at] = index;
            }
        }
        let Some(&last) = tails.last() else {
            return self.replace(old, new);
        };
        let mut anchors = Vec::with_capacity(tails.len());
        let mut at = last;
        while at != usize::MAX {
            anchors.push(shared[at]);
            at = before[at];
        }
        let (mut from, mut to) = (old.start, new.start);
        for &(a, b) in anchors.iter().rev() {
            self.compare(from..a, to..b, PART_CELLS);
            self.edits.push(Edit::Keep(a));
            (from, to) = (a + 1, b + 1);
        }
        self.compare(from..old.end, to..new.end, PART_CELLS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rebuilt(old: &[&str], new: &[&str]) -> (Vec<String>, (u32, u32)) {
        let edits = line_edits(old, new);
        let mut out = Vec::new();
        let mut next = 0;
        for edit in &edits {
            match *edit {
                Edit::Keep(at) => {
                    assert_eq!(at, next);
                    next += 1;
                    out.push(old[at].to_owned());
                }
                Edit::Delete(at) => {
                    assert_eq!(at, next);
                    next += 1;
                }
                Edit::Insert(at) => out.push(new[at].to_owned()),
            }
        }
        assert_eq!(next, old.len());
        (out, count_edits(&edits))
    }

    #[test]
    fn splits_lines_without_an_empty_last_one() {
        assert_eq!(split_lines(""), Vec::<&str>::new());
        assert_eq!(split_lines("a"), ["a"]);
        assert_eq!(split_lines("a\n"), ["a"]);
        assert_eq!(split_lines("a\n\n"), ["a", ""]);
        assert_eq!(split_lines("\n"), [""]);
    }

    #[test]
    fn finds_a_small_change_in_a_large_text() {
        let old: Vec<String> = (0..9000).map(|n| format!("line {n}")).collect();
        let mut new = old.clone();
        new[700] = "changed".into();
        new.insert(8000, "added".into());
        new.remove(30);
        let old: Vec<&str> = old.iter().map(String::as_str).collect();
        let new: Vec<&str> = new.iter().map(String::as_str).collect();
        let (text, counts) = rebuilt(&old, &new);
        assert_eq!(text, new);
        assert_eq!(counts, (2, 2));
    }

    #[test]
    fn a_large_rewrite_stays_bounded_and_correct() {
        let old: Vec<String> = (0..6000).map(|n| format!("old {}", n % 50)).collect();
        let new: Vec<String> = (0..6000).map(|n| format!("new {}", n % 50)).collect();
        let old: Vec<&str> = old.iter().map(String::as_str).collect();
        let new: Vec<&str> = new.iter().map(String::as_str).collect();
        let (text, counts) = rebuilt(&old, &new);
        assert_eq!(text, new);
        assert_eq!(counts, (6000, 6000));
        assert_eq!(rebuilt(&old, &old).1, (0, 0));
        assert_eq!(rebuilt(&old, &[]).1, (0, 6000));
    }
}

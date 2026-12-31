//! How a thread's items become timeline rows, ported from `apps/web/src/components/chat`:
//! `Timeline.tsx`, `Items.tsx`, `diffLines.ts`, `subagent.ts`, `turnMeta.ts`, `historyEdit.ts`.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::{
    cell::RefCell,
    hash::{DefaultHasher, Hash, Hasher},
};

use serde_json::Value;
use verre_proto::{
    diff::{line_edits, only_ending_differs, split_lines, text_counts, Edit},
    rpc::GitStatusResult,
    Item, ItemKind, MessagePhase, NoticeLevel, StopReason, ThreadStatus, ToolCall, ToolContent,
    ToolKind, ToolStatus,
};

// --- diffs ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Add,
    Del,
    Context,
    Hunk,
    /// The line above it ends the file without a newline.
    Ending,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub text: String,
    /// Where the line is in its file, when that is known: in the old one for a removed line.
    pub number: Option<u32>,
}

fn line(kind: LineKind, text: &str) -> DiffLine {
    DiffLine {
        kind,
        text: text.to_owned(),
        number: None,
    }
}

/// The first line of each side in `@@ -12,3 +14,4 @@`.
fn hunk_start(line: &str) -> Option<(u32, u32)> {
    let mut parts = line.split(' ').skip(1);
    let mut side = |sign| {
        let part = parts.next()?.strip_prefix(sign)?;
        part.split(',').next()?.parse().ok()
    };
    Some((side('-')?, side('+')?))
}

fn parse_unified(unified: &str) -> Vec<DiffLine> {
    let lines = split_lines(unified);
    if !lines.iter().any(|l| l.starts_with("@@")) {
        if unified.starts_with("diff --git") {
            return Vec::new();
        }
        return lines.iter().map(|l| line(LineKind::Add, l)).collect();
    }
    let mut out = Vec::new();
    // Inside a hunk "--- " is a deleted line that begins with "-- ", such as a SQL comment.
    let mut in_hunk = false;
    let mut at: Option<(u32, u32)> = None;
    for l in lines {
        if l.starts_with("diff --git") {
            in_hunk = false;
        } else if l.starts_with("@@") {
            in_hunk = true;
            at = hunk_start(l);
            out.push(line(LineKind::Hunk, l));
        }
        if !in_hunk || l.starts_with("@@") {
            continue;
        }
        let (kind, text) = match l.as_bytes().first() {
            Some(b'+') => (LineKind::Add, &l[1..]),
            Some(b'-') => (LineKind::Del, &l[1..]),
            Some(b'\\') => (LineKind::Ending, ""),
            Some(b' ') => (LineKind::Context, &l[1..]),
            _ => (LineKind::Context, l),
        };
        let number = at.as_mut().and_then(|(old, new)| {
            let number = match kind {
                LineKind::Del => *old,
                LineKind::Add | LineKind::Context => *new,
                _ => return None,
            };
            *old += u32::from(kind != LineKind::Add);
            *new += u32::from(kind != LineKind::Del);
            Some(number)
        });
        out.push(DiffLine {
            number,
            ..line(kind, text)
        });
    }
    out
}

/// Nothing when no line differs. The texts may be parts of a file, so their lines go unnumbered.
fn line_diff(old: &str, new: &str) -> Vec<DiffLine> {
    let (a, b) = (split_lines(old), split_lines(new));
    if only_ending_differs(old, new) {
        let last = a.last().copied().unwrap_or_default();
        let mut out: Vec<DiffLine> = a[..a.len() - 1]
            .iter()
            .map(|l| line(LineKind::Context, l))
            .collect();
        for (kind, text) in [(LineKind::Del, old), (LineKind::Add, new)] {
            out.push(line(kind, last));
            if !text.ends_with('\n') {
                out.push(line(LineKind::Ending, ""));
            }
        }
        return out;
    }
    let edits = line_edits(&a, &b);
    if edits.iter().all(|edit| matches!(edit, Edit::Keep(_))) {
        return Vec::new();
    }
    edits
        .into_iter()
        .map(|edit| match edit {
            Edit::Keep(at) => line(LineKind::Context, a[at]),
            Edit::Delete(at) => line(LineKind::Del, a[at]),
            Edit::Insert(at) => line(LineKind::Add, b[at]),
        })
        .collect()
}

pub fn diff_lines(content: &ToolContent) -> Vec<DiffLine> {
    let ToolContent::Diff {
        old_text,
        new_text,
        unified,
        ..
    } = content
    else {
        return Vec::new();
    };
    if let Some(unified) = unified.as_deref().filter(|u| !u.is_empty()) {
        return parse_unified(unified);
    }
    let new = new_text.as_deref().unwrap_or_default();
    match old_text {
        None => split_lines(new)
            .into_iter()
            .zip(1..)
            .map(|(l, number)| DiffLine {
                number: Some(number),
                ..line(LineKind::Add, l)
            })
            .collect(),
        Some(old) => line_diff(old, new),
    }
}

/// One row of a drawn diff, by the place of its line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffRow {
    Line(usize),
    /// Unchanged lines left out until the reader asks for them.
    Fold {
        start: usize,
        count: usize,
    },
}

/// Unchanged lines kept on each side of a change.
const DIFF_CONTEXT: usize = 3;
/// Fewer hidden lines than this are not worth a button.
const DIFF_FOLD: usize = 4;

/// The rows of a diff with long unchanged stretches left out, but for those in `opened`, which
/// holds where each one starts.
pub fn diff_rows(lines: &[DiffLine], opened: &HashSet<usize>) -> Vec<DiffRow> {
    let mut rows = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        if lines[at].kind != LineKind::Context {
            rows.push(DiffRow::Line(at));
            at += 1;
            continue;
        }
        let end = lines[at..]
            .iter()
            .position(|l| l.kind != LineKind::Context)
            .map_or(lines.len(), |length| at + length);
        let start = if at == 0 { 0 } else { at + DIFF_CONTEXT };
        let stop = if end == lines.len() {
            end
        } else {
            end.saturating_sub(DIFF_CONTEXT)
        };
        if stop >= start + DIFF_FOLD && !opened.contains(&start) {
            rows.extend((at..start).map(DiffRow::Line));
            rows.push(DiffRow::Fold {
                start,
                count: stop - start,
            });
            rows.extend((stop..end).map(DiffRow::Line));
        } else {
            rows.extend((at..end).map(DiffRow::Line));
        }
        at = end;
    }
    rows
}

/// The counts of one diff, kept by its text: rows ask again on every frame.
fn counted(block: &ToolContent) -> (u64, u64) {
    thread_local! {
        static COUNTED: RefCell<HashMap<u64, (u64, u64)>> = RefCell::default();
    }
    let mut hasher = DefaultHasher::new();
    if let ToolContent::Diff {
        old_text,
        new_text,
        unified,
        ..
    } = block
    {
        (old_text, new_text, unified).hash(&mut hasher);
    }
    let key = hasher.finish();
    if let Some(found) = COUNTED.with_borrow(|counted| counted.get(&key).copied()) {
        return found;
    }
    let found = match block {
        ToolContent::Diff {
            old_text: Some(old),
            new_text,
            unified,
            ..
        } if unified.as_deref().is_none_or(str::is_empty) => {
            let (added, removed) = text_counts(old, new_text.as_deref().unwrap_or_default());
            (u64::from(added), u64::from(removed))
        }
        _ => {
            let lines = diff_lines(block);
            let count =
                |kind: LineKind| lines.iter().filter(|line| line.kind == kind).count() as u64;
            (count(LineKind::Add), count(LineKind::Del))
        }
    };
    COUNTED.with_borrow_mut(|counted| {
        if counted.len() >= 1000 {
            counted.clear();
        }
        counted.insert(key, found);
    });
    found
}

/// What the counts and names of a call come from: the summary that stands in for its body, not
/// also the older body kept behind it.
pub fn summed(content: &[ToolContent]) -> &[ToolContent] {
    match content {
        [ToolContent::Omitted { .. }, ..] => &content[..1],
        _ => content,
    }
}

/// Added and removed lines, also from bodies a history page left out.
pub fn diff_stats(content: &[ToolContent]) -> (u64, u64) {
    let (mut added, mut removed) = (0u64, 0u64);
    for block in summed(content) {
        match block {
            ToolContent::Omitted { files, .. } => {
                for file in files {
                    added += u64::from(file.additions);
                    removed += u64::from(file.deletions);
                }
            }
            ToolContent::Diff { .. } => {
                let (a, r) = counted(block);
                added += a;
                removed += r;
            }
            _ => {}
        }
    }
    (added, removed)
}

/// A file this thread's own edit calls changed.
#[derive(Debug, Default, PartialEq)]
pub struct EditedFile<'a> {
    pub path: &'a str,
    pub added: u64,
    pub removed: u64,
    /// The edits themselves, as far as their text is here.
    pub blocks: Vec<&'a ToolContent>,
    /// Items whose text still has to be read, or read again.
    pub omitted: Vec<&'a str>,
}

/// Files this thread's own edit calls changed, aggregated by path.
pub fn edited_files(items: &[Item]) -> Vec<EditedFile<'_>> {
    let mut files: Vec<EditedFile> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    for item in items {
        let ItemKind::ToolCall(call) = &item.kind else {
            continue;
        };
        if !matches!(
            call.kind,
            ToolKind::Edit | ToolKind::Delete | ToolKind::Move
        ) || call.status == ToolStatus::Failed
        {
            continue;
        }
        let diffs: Vec<(&str, &ToolContent)> = body(call)
            .iter()
            .filter_map(|block| match block {
                ToolContent::Diff { path, .. } => Some((path.as_str(), block)),
                _ => None,
            })
            .collect();
        let mut add = |path, added, removed, block: Option<_>, omitted: Option<_>| {
            let at = *index.entry(path).or_insert_with(|| {
                files.push(EditedFile {
                    path,
                    ..Default::default()
                });
                files.len() - 1
            });
            let file = &mut files[at];
            file.added += added;
            file.removed += removed;
            file.blocks.extend(block);
            if omitted.is_some() && file.omitted.last().copied() != omitted {
                file.omitted.extend(omitted);
            }
        };
        if let Some(ToolContent::Omitted { files, .. }) = call.content.first() {
            for (at, file) in files.iter().enumerate() {
                let older = diffs.get(at).filter(|(path, _)| *path == file.path);
                add(
                    file.path.as_str(),
                    u64::from(file.additions),
                    u64::from(file.deletions),
                    older.map(|(_, block)| *block),
                    Some(item.id.as_str()),
                );
            }
        } else {
            for (path, block) in diffs {
                let (added, removed) = diff_stats(std::slice::from_ref(block));
                add(path, added, removed, Some(block), None);
            }
        }
    }
    files
}

/// How many files changed, counting those a folder entry stands for or the list leaves out.
pub fn changed_count(status: &GitStatusResult) -> u32 {
    status.total.unwrap_or_else(|| listed_count(status))
}

/// How many of the changed files the list shows.
pub fn listed_count(status: &GitStatusResult) -> u32 {
    status
        .files
        .iter()
        .map(|file| file.files.unwrap_or(1))
        .sum()
}

// --- tool titles ---------------------------------------------------------------------------------

/// Agents often run commands through a shell wrapper; show the command the user cares about.
pub fn unwrap_shell(command: &str) -> String {
    let trimmed = command.trim();
    let (program, rest) = match trimmed.strip_prefix('"') {
        Some(quoted) => match quoted.split_once('"') {
            Some((program, rest)) => (program, rest),
            None => return command.to_owned(),
        },
        None => match trimmed.split_once(char::is_whitespace) {
            Some((program, rest)) => (program, rest),
            None => return command.to_owned(),
        },
    };
    let name = program
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(program)
        .to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    if !matches!(name, "pwsh" | "powershell" | "bash" | "sh" | "zsh" | "cmd") {
        return command.to_owned();
    }
    let mut rest = rest.trim_start();
    loop {
        let Some((flag, after)) = rest.split_once(char::is_whitespace) else {
            return command.to_owned();
        };
        let lower = flag.to_ascii_lowercase();
        match lower.as_str() {
            "-noprofile" | "-nologo" | "-noninteractive" => rest = after.trim_start(),
            "-command" | "-c" | "-lc" | "/c" => {
                let inner = after.trim();
                let quote = inner.chars().next();
                return match quote {
                    Some(q @ ('"' | '\'')) if inner.len() > 1 && inner.ends_with(q) => {
                        inner[1..inner.len() - 1].to_owned()
                    }
                    _ => inner.to_owned(),
                };
            }
            _ => return command.to_owned(),
        }
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

pub fn tool_title(call: &ToolCall) -> String {
    if call.kind == ToolKind::Execute {
        let unwrapped = unwrap_shell(&call.title);
        let mut lines = unwrapped.split('\n').filter(|l| !l.trim().is_empty());
        let Some(first) = lines.next() else {
            return call.title.clone();
        };
        return if lines.next().is_some() {
            format!("{first} …")
        } else {
            first.to_owned()
        };
    }
    let paths: Vec<&str> = summed(&call.content)
        .iter()
        .flat_map(|block| match block {
            ToolContent::Diff { path, .. } => vec![path.as_str()],
            ToolContent::Omitted { files, .. } => files.iter().map(|f| f.path.as_str()).collect(),
            _ => Vec::new(),
        })
        .collect();
    if call.kind == ToolKind::Edit && !paths.is_empty() && !call.title.contains(['.', '/', '\\']) {
        let names: Vec<&str> = paths.iter().map(|p| file_name(p)).collect();
        let more = if names.len() > 3 {
            format!(" +{}", names.len() - 3)
        } else {
            String::new()
        };
        return format!(
            "{} · {}{more}",
            call.title,
            names[..names.len().min(3)].join(", ")
        );
    }
    call.title.clone()
}

/// The file a step is about, when it is one.
pub fn file_of(call: &ToolCall) -> Option<&str> {
    let first = call.locations.first()?.path.as_str();
    let one = call.locations.iter().all(|place| place.path == first);
    (one && !first.is_empty()).then_some(first)
}

fn flat(value: &str) -> String {
    value
        .replace("**", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// While thinking streams, the newest heading (or sentence) shows progress; afterwards the start.
pub fn reasoning_preview(text: &str, streaming: bool) -> String {
    if !streaming {
        return flat(text);
    }
    let heading = text.lines().rev().find_map(|line| {
        let line = line.trim_matches([' ', '\t']);
        let inner = line.strip_prefix("**")?.strip_suffix("**")?;
        (!inner.is_empty()).then_some(inner)
    });
    if let Some(heading) = heading {
        return flat(heading);
    }
    // The last block of non-blank lines.
    let lines: Vec<&str> = text.lines().collect();
    let end = lines
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(0, |at| at + 1);
    let start = lines[..end]
        .iter()
        .rposition(|line| line.trim().is_empty())
        .map_or(0, |at| at + 1);
    let paragraph = flat(&lines[start..end].join("\n"));
    let chars: Vec<char> = paragraph.chars().collect();
    let (mut start, mut previous) = (0, 0);
    for at in 0..chars.len().saturating_sub(1) {
        let c = chars[at];
        if "。！？".contains(c) || (".!?".contains(c) && chars[at + 1] == ' ') {
            previous = start;
            start = at + 1;
        }
    }
    let last: String = chars[start..].iter().collect::<String>().trim().to_owned();
    if start > 0 && last.chars().count() < 12 {
        chars[previous..]
            .iter()
            .collect::<String>()
            .trim()
            .to_owned()
    } else {
        last
    }
}

// --- subagents -----------------------------------------------------------------------------------

/// Whether the body of this call still has to be read, or read again.
pub fn omitted(call: &ToolCall) -> bool {
    matches!(call.content.first(), Some(ToolContent::Omitted { .. }))
}

/// The body to show for a call. While a newer one is on its way this is the last one read, kept
/// behind the summary.
pub fn body(call: &ToolCall) -> &[ToolContent] {
    &call.content[usize::from(omitted(call))..]
}

/// Whether an open row has anything to show yet besides the raw data.
pub fn has_body(call: &ToolCall) -> bool {
    !body(call).is_empty() || steps(call).is_some()
}

/// Keeps the body last read behind the summary of a call that has changed since.
pub fn keep_body(call: &mut ToolCall, last: &ToolCall) {
    if omitted(call) {
        call.content.truncate(1);
        call.content.extend_from_slice(body(last));
        call.input.clone_from(&last.input);
        call.output.clone_from(&last.output);
    }
}

fn shown_step(item: &Item) -> bool {
    match &item.kind {
        ItemKind::AgentMessage { text, .. } | ItemKind::Reasoning { text, .. } => {
            !text.trim().is_empty()
        }
        ItemKind::AgentContent { .. } | ItemKind::ToolCall(_) | ItemKind::Notice { .. } => true,
        _ => false,
    }
}

/// The steps of a subagent nested inside this call. `None` when the call is not such a subagent;
/// empty when it has nothing to show yet or its steps were left out of the history page.
pub fn subagent_items(call: &ToolCall, ordinal: u64) -> Option<Vec<Item>> {
    let Some(nested) = steps(call) else {
        return has_subagent(call).then(Vec::new);
    };
    // A step is live only while the call is: stopping the call leaves its open steps unfinished.
    let ordinal = if call.status == ToolStatus::InProgress {
        ordinal
    } else {
        0
    };
    Some(
        nested
            .iter()
            .filter_map(|step| {
                let id = step.get("id")?.as_str()?;
                let mut kind = step.get("kind")?.as_object()?.clone();
                kind.insert("id".into(), id.into());
                kind.insert("ordinal".into(), ordinal.into());
                kind.insert("ts".into(), step.get("ts").cloned().unwrap_or(Value::Null));
                kind.insert(
                    "turnId".into(),
                    step.get("turnId").cloned().unwrap_or(Value::Null),
                );
                serde_json::from_value::<Item>(Value::Object(kind)).ok()
            })
            .filter(shown_step)
            .collect(),
    )
}

fn steps(call: &ToolCall) -> Option<&Vec<Value>> {
    let steps = call.output.as_ref()?.get("subagentItems")?.as_array()?;
    (!steps.is_empty()).then_some(steps)
}

fn has_subagent(call: &ToolCall) -> bool {
    match call.content.first() {
        Some(ToolContent::Omitted { subagent, .. }) => *subagent,
        _ => steps(call).is_some(),
    }
}

/// One line on what the subagent did last.
pub fn subagent_activity(call: &ToolCall, items: &[Item]) -> String {
    if let Some(ToolContent::Omitted { activity, .. }) = call.content.first() {
        return activity.clone().unwrap_or_default();
    }
    items
        .iter()
        .rev()
        .find_map(|item| match &item.kind {
            ItemKind::ToolCall(call) => Some(call.title.clone()),
            ItemKind::AgentMessage { text, .. } | ItemKind::Reasoning { text, .. } => {
                Some(text.trim().lines().next().unwrap_or_default().to_owned())
            }
            _ => None,
        })
        .unwrap_or_default()
}

// --- turns ---------------------------------------------------------------------------------------
// Ported from `turnFold.ts`, which adapts T3 Code's deriveTurnFolds (MIT).

/// Steps of a running turn that one group keeps in view.
pub const LIVE_STEP_LIMIT: usize = 5;
/// Intermediate replies wider than this stay on screen. CJK and fullwidth characters take two
/// columns.
pub const NARRATION_COLUMNS: usize = 200;

/// How the thread's last turn stands when its history holds no turn end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TurnTail {
    Running,
    Error,
    #[default]
    Settled,
}

impl TurnTail {
    /// `window` is a view over older history, whose turns have all settled.
    pub fn of(status: ThreadStatus, window: bool) -> Self {
        match status {
            _ if window => Self::Settled,
            ThreadStatus::Running | ThreadStatus::AwaitingInput => Self::Running,
            ThreadStatus::Error => Self::Error,
            _ => Self::Settled,
        }
    }
}

fn wide(c: char) -> bool {
    matches!(c,
        '\u{1100}'..='\u{115f}'
        | '\u{2e80}'..='\u{303e}'
        | '\u{3041}'..='\u{33ff}'
        | '\u{3400}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}'
        | '\u{a000}'..='\u{a4cf}'
        | '\u{ac00}'..='\u{d7a3}'
        | '\u{f900}'..='\u{faff}'
        | '\u{fe30}'..='\u{fe4f}'
        | '\u{ff00}'..='\u{ff60}'
        | '\u{ffe0}'..='\u{ffe6}'
        | '\u{1f300}'..='\u{1f64f}'
        | '\u{1f900}'..='\u{1f9ff}'
        | '\u{20000}'..='\u{3fffd}')
}

pub fn display_columns(text: &str) -> usize {
    text.chars().map(|c| if wide(c) { 2 } else { 1 }).sum()
}

/// A heading, quote, code fence, list item or table row where `line` starts.
fn block_marker(line: &str) -> bool {
    let body = line.trim_start_matches(' ');
    if line.len() - body.len() > 3 {
        return false;
    }
    let spaced = |rest: &str| rest.starts_with(char::is_whitespace);
    if ["```", "~~~", ">", "|"].iter().any(|m| body.starts_with(m)) {
        return true;
    }
    let hashes = body.len() - body.trim_start_matches('#').len();
    if (1..=6).contains(&hashes) && spaced(&body[hashes..]) {
        return true;
    }
    if body.starts_with(['-', '*', '+']) && spaced(&body[1..]) {
        return true;
    }
    let digits = body.len() - body.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if (1..=9).contains(&digits)
        && body[digits..].starts_with(['.', ')'])
        && spaced(&body[digits + 1..])
    {
        return true;
    }
    // A table rule without outer pipes, as in `--- | ---`.
    let rule = body.strip_prefix(':').unwrap_or(body);
    let after = rule.trim_start_matches('-');
    rule.len() - after.len() >= 3
        && after
            .strip_prefix(':')
            .unwrap_or(after)
            .trim_start()
            .starts_with('|')
}

/// Short process talk such as "Let me check the tests." rather than content worth rereading.
pub fn is_narration(text: &str) -> bool {
    let body = text.trim();
    let block = std::iter::once(0)
        .chain(body.match_indices('\n').map(|(at, _)| at + 1))
        .any(|start| block_marker(&body[start..]));
    let lines: Vec<&str> = body.split('\n').collect();
    let paragraphs = lines.len() > 2
        && lines[1..lines.len() - 1]
            .iter()
            .any(|line| line.chars().all(|c| matches!(c, ' ' | '\t' | '\r')));
    !block && !paragraphs && display_columns(body) <= NARRATION_COLUMNS
}

pub fn is_pending_request(item: &Item) -> bool {
    matches!(&item.kind, ItemKind::Request(request) if request.resolution.is_none() && !request.auto_allowed)
}

fn unsettled(item: &Item) -> bool {
    match &item.kind {
        ItemKind::AgentMessage { streaming, .. } | ItemKind::Reasoning { streaming, .. } => {
            *streaming
        }
        ItemKind::ToolCall(call) => {
            matches!(call.status, ToolStatus::InProgress | ToolStatus::Pending)
        }
        _ => is_pending_request(item),
    }
}

/// Rows drawn as compact log lines.
pub fn is_log_row(item: &Item) -> bool {
    match &item.kind {
        ItemKind::Reasoning { .. } | ItemKind::ToolCall(_) | ItemKind::Notice { .. } => true,
        ItemKind::Request(_) => !is_pending_request(item),
        _ => false,
    }
}

fn is_startup_notice(text: &str) -> bool {
    text.contains("unrecognized configuration setting")
        || text.contains("Under-development features enabled:")
        || text.contains("suppress_unstable_features_warning")
}

/// Work shown as a compact row. Child threads, warnings and errors keep their own place.
fn is_step(item: &Item) -> bool {
    match &item.kind {
        ItemKind::Reasoning { .. } => true,
        ItemKind::ToolCall(call) => call.child_thread_ids.is_empty() && !has_subagent(call),
        ItemKind::Notice { level, text, .. } => {
            *level == NoticeLevel::Info
                || (*level == NoticeLevel::Warning && is_startup_notice(text))
        }
        ItemKind::Request(_) => !is_pending_request(item),
        _ => false,
    }
}

/// Turns as the timeline holds them: a prompt opens one, its turn end closes it, a steer joins
/// it.
pub fn split_turns(items: &[&Item]) -> Vec<Range<usize>> {
    let mut turns = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut start = 0;
    for (at, item) in items.iter().enumerate() {
        match item.kind {
            ItemKind::UserMessage { .. } => {
                let opens = item.turn_id.as_deref().is_none_or(|id| !seen.contains(id));
                if let Some(id) = &item.turn_id {
                    seen.insert(id);
                }
                if opens && at > start {
                    turns.push(start..at);
                    start = at;
                }
            }
            ItemKind::TurnEnd { .. } => {
                turns.push(start..at + 1);
                start = at + 1;
            }
            _ => {}
        }
    }
    if start < items.len() {
        turns.push(start..items.len());
    }
    turns
}

fn turn_end<'a>(turn: &[&'a Item]) -> Option<&'a Item> {
    turn.last()
        .copied()
        .filter(|item| matches!(item.kind, ItemKind::TurnEnd { .. }))
}

/// Turns still being worked on. A steer whose turn is not yet known keeps the one before it
/// open.
fn open_turns(items: &[&Item], turns: &[Range<usize>], tail: TurnTail) -> Vec<bool> {
    let mut open = vec![false; turns.len()];
    if tail != TurnTail::Running {
        return open;
    }
    for at in (0..turns.len()).rev() {
        let continues = turns.get(at + 1).is_none_or(|next| {
            let first = items[next.start];
            open[at + 1]
                && matches!(first.kind, ItemKind::UserMessage { .. })
                && first.turn_id.is_none()
        });
        open[at] = continues && turn_end(&items[turns[at].clone()]).is_none();
    }
    open
}

/// Only a turn that ended normally folds; one the history closed without an end counts as
/// normal.
fn can_fold(turn: &[&Item], open: bool, failed_tail: bool) -> bool {
    if let Some(ItemKind::TurnEnd { stop_reason, .. }) = turn_end(turn).map(|item| &item.kind) {
        return *stop_reason == StopReason::EndTurn;
    }
    !open && !failed_tail && !turn.iter().any(|item| unsettled(item))
}

fn is_answer_phase(phase: Option<MessagePhase>) -> bool {
    matches!(
        phase,
        Some(MessagePhase::FinalAnswer | MessagePhase::PartialAnswer)
    )
}

fn last_reply(turn: &[&Item]) -> Option<usize> {
    turn.iter().rposition(|item| {
        matches!(&item.kind, ItemKind::AgentMessage { text, streaming, .. }
            if *streaming || !text.trim().is_empty())
    })
}

/// What a finished turn tucks away, one group for each stretch between steers: positions of its
/// steps and narration, never its last reply.
fn folded_groups(turn: &[&Item]) -> Vec<Vec<usize>> {
    let reply = last_reply(turn);
    let last_work = turn.iter().rposition(|item| {
        matches!(
            item.kind,
            ItemKind::Reasoning { .. } | ItemKind::ToolCall(_)
        )
    });
    let folds = |at: usize, item: &Item| {
        let ItemKind::AgentMessage {
            text,
            streaming,
            phase,
        } = &item.kind
        else {
            return is_step(item);
        };
        if *streaming || reply.is_none_or(|reply| at >= reply) || is_answer_phase(*phase) {
            return false;
        }
        *phase == Some(MessagePhase::Commentary)
            || (last_work.is_some_and(|work| at < work) && is_narration(text))
    };
    let mut groups = vec![Vec::new()];
    for (at, item) in turn.iter().enumerate() {
        if matches!(item.kind, ItemKind::UserMessage { .. }) {
            groups.push(Vec::new());
        } else if folds(at, item) {
            groups.last_mut().unwrap().push(at);
        }
    }
    // A lone step is no shorter folded.
    groups.retain(|group| match group[..] {
        [] => false,
        [only] => matches!(turn[only].kind, ItemKind::AgentMessage { .. }),
        _ => true,
    });
    groups
}

/// Narration that later tool calls have moved past. What answers something keeps the colour of an
/// answer wherever it stands, and a turn that ended normally keeps its last reply as one.
fn muted_replies<'a>(turn: &[&'a Item], answered: bool) -> HashSet<&'a str> {
    let mut muted = HashSet::new();
    let reply = last_reply(turn);
    let mut followed_by_tool = false;
    for (at, item) in turn.iter().enumerate().rev() {
        match &item.kind {
            ItemKind::ToolCall(_) => followed_by_tool = true,
            ItemKind::AgentMessage { text, phase, .. }
                if followed_by_tool
                    && !is_answer_phase(*phase)
                    && !(answered && reply == Some(at))
                    && (*phase == Some(MessagePhase::Commentary) || is_narration(text)) =>
            {
                muted.insert(item.id.as_str());
            }
            _ => {}
        }
    }
    muted
}

// --- rows ----------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoldSummary {
    pub duration_ms: Option<u64>,
    pub steps: usize,
    pub notes: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// Index into the items. `muted` replies were moved past by later work.
    Item { at: usize, muted: bool },
    /// Consecutive steps outside a fold; `limit` keeps only the latest in view.
    Steps {
        items: Vec<usize>,
        limit: Option<usize>,
    },
    /// The line a finished turn's steps and narration are tucked behind. `items` are the folded
    /// ones; an open fold lists them again after it, in their places.
    Fold {
        id: String,
        items: Vec<usize>,
        open: bool,
        summary: FoldSummary,
    },
}

impl Segment {
    pub fn items(&self) -> &[usize] {
        match self {
            Segment::Item { at, .. } => std::slice::from_ref(at),
            Segment::Steps { items, .. } | Segment::Fold { items, .. } => items,
        }
    }
}

/// The `expanded` entry under which the older steps of a group are shown.
pub fn earlier_key(first: &str) -> String {
    format!("earlier:{first}")
}

/// How many steps a group leaves out above its latest ones.
pub fn earlier_steps(steps: usize, limit: Option<usize>) -> usize {
    limit.map_or(0, |limit| steps.saturating_sub(limit))
}

/// The `expanded` entry that keeps thinking closed while it still streams.
pub fn closed_thought_key(id: &str) -> String {
    format!("closed:{id}")
}

/// Until the reader chooses, thinking shows while it streams and folds to its preview after.
pub fn thought_open(id: &str, streaming: bool, expanded: &dyn Fn(&str) -> bool) -> bool {
    expanded(id) || (streaming && !expanded(&closed_thought_key(id)))
}

/// Space above a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    None,
    Tight,
    Log,
    Normal,
    Turn,
}

impl Gap {
    pub fn pixels(self) -> f32 {
        match self {
            Gap::None => 0.,
            Gap::Tight => 6.,
            Gap::Log => 8.,
            Gap::Normal => 16.,
            Gap::Turn => 24.,
        }
    }
}

pub fn gap(items: &[Item], previous: Option<&Segment>, current: &Segment) -> Gap {
    let Some(previous) = previous else {
        return Gap::None;
    };
    // A fold line stands for no single item.
    let edge = |segment: &Segment, at: Option<&usize>| match segment {
        Segment::Fold { .. } => None,
        _ => at.and_then(|&at| items.get(at)),
    };
    let before = edge(previous, previous.items().last());
    let item = edge(current, current.items().first());
    let turn_end = |item: &Item| matches!(item.kind, ItemKind::TurnEnd { .. });
    if item.is_some_and(turn_end) {
        return Gap::Tight;
    }
    if before.is_some_and(turn_end)
        || item.is_some_and(|item| matches!(item.kind, ItemKind::UserMessage { .. }))
    {
        return Gap::Turn;
    }
    let Some(before) = before else {
        return Gap::Log;
    };
    let previous_log = matches!(previous, Segment::Steps { .. }) || is_log_row(before);
    let current_log =
        item.is_none_or(|item| matches!(current, Segment::Steps { .. }) || is_log_row(item));
    match (previous_log, current_log) {
        (true, true) if item.is_some() => Gap::None,
        (false, false) => Gap::Normal,
        _ => Gap::Log,
    }
}

/// Rows over the shown `items`, where `at[i]` is the loaded index of `items[i]`, and every item
/// a fold holds, open or not.
fn segments<'a>(
    items: &[&'a Item],
    at: &[usize],
    tail: TurnTail,
    expanded: &HashSet<String>,
) -> (Vec<Segment>, HashSet<&'a str>) {
    let turns = split_turns(items);
    let open = open_turns(items, &turns, tail);
    let mut segments: Vec<Segment> = Vec::new();
    let mut hidden: HashSet<&str> = HashSet::new();
    for (index, range) in turns.iter().enumerate() {
        let turn = &items[range.clone()];
        let live = open[index];
        let failed_tail = tail == TurnTail::Error && index + 1 == turns.len();
        let normal = can_fold(turn, live, failed_tail);
        let groups = if normal {
            folded_groups(turn)
        } else {
            Vec::new()
        };
        let group_of: HashMap<usize, usize> = groups
            .iter()
            .enumerate()
            .flat_map(|(group, places)| places.iter().map(move |&place| (place, group)))
            .collect();
        let muted = muted_replies(turn, normal);
        let end = turn_end(turn);
        for (place, item) in turn.iter().enumerate() {
            let position = range.start + place;
            let group = group_of.get(&place).copied();
            if let Some(group) = group {
                hidden.insert(&item.id);
                let folded = &groups[group];
                // Named after its last item, which stays when older history loads above.
                let id = format!("fold:{}", turn[folded[folded.len() - 1]].id);
                let is_open = expanded.contains(&id);
                if place == folded[0] {
                    let count = |wanted: fn(&ItemKind) -> bool| {
                        folded.iter().filter(|&&p| wanted(&turn[p].kind)).count()
                    };
                    let notes = count(|kind| matches!(kind, ItemKind::AgentMessage { .. }));
                    segments.push(Segment::Fold {
                        id,
                        items: folded.iter().map(|&p| at[range.start + p]).collect(),
                        open: is_open,
                        summary: FoldSummary {
                            // The top line keeps the whole turn's time, steers included.
                            duration_ms: match end.map(|end| &end.kind) {
                                Some(ItemKind::TurnEnd { duration_ms, .. }) if group == 0 => {
                                    *duration_ms
                                }
                                _ => None,
                            },
                            steps: folded.len() - notes,
                            notes,
                            failed: count(|kind| {
                                matches!(kind, ItemKind::ToolCall(call)
                                    if call.status == ToolStatus::Failed)
                            }),
                        },
                    });
                }
                if !is_open {
                    continue;
                }
            }
            if !is_step(item) {
                segments.push(Segment::Item {
                    at: at[position],
                    muted: group.is_some() || muted.contains(item.id.as_str()),
                });
            } else if let Some(Segment::Steps { items, .. }) = segments.last_mut() {
                items.push(at[position]);
            } else {
                segments.push(Segment::Steps {
                    items: vec![at[position]],
                    limit: live.then_some(LIVE_STEP_LIMIT),
                });
            }
        }
    }
    (segments, hidden)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnMeta {
    pub started_at: Option<i64>,
    /// Ran with another model or effort than the turn before.
    pub changed: bool,
    /// The agent answered a message with nothing at all.
    pub silent: bool,
}

/// Everything the timeline derives from the loaded items.
#[derive(Debug, Clone, Default)]
pub struct Timeline {
    pub segments: Vec<Segment>,
    /// The answer text of each turn, on its `turn_end` item.
    pub answers: HashMap<String, String>,
    /// Turns the history closed without a `turn_end`: a copy footer under their last answer.
    pub fallbacks: HashMap<String, String>,
    pub last_turn_end: Option<String>,
    pub turns: HashMap<String, TurnMeta>,
}

/// The replies each turn leaves on screen, for copying. A `turn_end` owns its turn's answer; a
/// turn that the native history closed without one gets a copy-only footer on its last settled
/// reply.
fn answers_by_turn(
    items: &[Item],
    running: bool,
    hidden: &HashSet<&str>,
) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut ends = HashMap::new();
    let mut fallbacks = HashMap::new();
    let items: Vec<&Item> = items.iter().collect();
    let turns = split_turns(&items);
    let tail = if running {
        TurnTail::Running
    } else {
        TurnTail::Settled
    };
    let open = open_turns(&items, &turns, tail);
    for (range, open) in turns.into_iter().zip(open) {
        let turn = &items[range];
        let mut texts = Vec::new();
        let mut last = None;
        let mut busy = false;
        for item in turn {
            if matches!(
                item.kind,
                ItemKind::UserMessage { .. } | ItemKind::TurnEnd { .. }
            ) {
                continue;
            }
            busy |= unsettled(item);
            if let ItemKind::AgentMessage {
                text,
                streaming: false,
                ..
            } = &item.kind
            {
                if !hidden.contains(item.id.as_str()) && !text.trim().is_empty() {
                    texts.push(answer_markdown(text));
                    last = Some(&item.id);
                }
            }
        }
        if let Some(end) = turn_end(turn) {
            ends.insert(end.id.clone(), texts.join("\n\n"));
        } else if let Some(last) = last.filter(|_| !busy && !open) {
            fallbacks.insert(last.clone(), texts.join("\n\n"));
        }
    }
    (ends, fallbacks)
}

fn turn_meta(items: &[Item]) -> HashMap<String, TurnMeta> {
    let mut meta = HashMap::new();
    let mut started_at = None;
    let (mut model, mut effort): (Option<&str>, Option<&str>) = (None, None);
    let (mut asked, mut responded) = (false, false);
    for item in items {
        match item.kind {
            ItemKind::UserMessage { .. } => {
                started_at = started_at.or(item.ts);
                asked = true;
            }
            ItemKind::TurnEnd { .. } => {}
            _ => responded = true,
        }
        let ItemKind::TurnEnd {
            run, duration_ms, ..
        } = &item.kind
        else {
            continue;
        };
        let differs = |now: Option<&str>, before: Option<&str>| {
            now.is_some() && before.is_some() && now != before
        };
        let started = started_at.take().or_else(|| {
            item.ts
                .zip(*duration_ms)
                .map(|(ts, duration)| ts - duration as i64)
        });
        meta.insert(
            item.id.clone(),
            TurnMeta {
                started_at: started,
                changed: differs(run.model.as_deref(), model)
                    || differs(run.effort.as_deref(), effort),
                silent: std::mem::take(&mut asked) & !std::mem::take(&mut responded),
            },
        );
        model = run.model.as_deref().or(model);
        effort = run.effort.as_deref().or(effort);
    }
    meta
}

/// Folds every loaded item into rows once, so a row never depends on where the window starts.
/// `dock_requests` hides unanswered requests, which the composer area shows instead, and
/// `expanded` holds the folds the reader opened.
pub fn build(
    items: &[Item],
    tail: TurnTail,
    dock_requests: bool,
    expanded: &HashSet<String>,
) -> Timeline {
    let (at, shown): (Vec<usize>, Vec<&Item>) = items
        .iter()
        .enumerate()
        .filter(|(_, item)| match &item.kind {
            ItemKind::AgentMessage {
                text, streaming, ..
            }
            | ItemKind::Reasoning { text, streaming } => *streaming || !text.trim().is_empty(),
            _ => !(dock_requests && is_pending_request(item)),
        })
        .unzip();
    let (segments, hidden) = segments(&shown, &at, tail, expanded);
    let (answers, fallbacks) = answers_by_turn(items, tail == TurnTail::Running, &hidden);
    let last_turn_end = segments.iter().rev().find_map(|segment| match segment {
        Segment::Item { at, .. } if matches!(items[*at].kind, ItemKind::TurnEnd { .. }) => {
            Some(items[*at].id.clone())
        }
        _ => None,
    });
    Timeline {
        segments,
        answers,
        fallbacks,
        last_turn_end,
        turns: turn_meta(items),
    }
}

/// State of the "Working for …" row, which shows only between visible live items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Working {
    /// Changes with each turn, so the elapsed clock restarts.
    pub turn_key: String,
    pub seed: Option<i64>,
}

pub fn working(items: &[Item]) -> Option<Working> {
    let after_end = items
        .iter()
        .rposition(|item| matches!(item.kind, ItemKind::TurnEnd { .. }));
    let tail = &items[after_end.map_or(0, |at| at + 1)..];
    if tail.iter().any(unsettled) {
        return None;
    }
    Some(Working {
        turn_key: after_end.map_or_else(|| "init".into(), |at| items[at].id.clone()),
        seed: tail
            .iter()
            .find(|item| matches!(item.kind, ItemKind::UserMessage { .. }))
            .and_then(|item| item.ts),
    })
}

/// Calls still `in_progress` at or before this ordinal are not shown as running: nothing watches
/// them any more.
pub fn unobserved_before(items: &[Item], observed: bool) -> Option<u64> {
    if observed {
        return None;
    }
    items
        .iter()
        .rev()
        .find(|item| matches!(item.kind, ItemKind::TurnEnd { .. }))
        .map(|item| item.ordinal)
}

/// The mark a turn that was cut short carries under it.
pub fn stop_label(reason: StopReason) -> Option<&'static str> {
    match reason {
        StopReason::Cancelled => Some("item.stop.cancelled"),
        StopReason::Error => Some("item.stop.error"),
        StopReason::EndTurn | StopReason::MaxTokens | StopReason::Refusal => None,
    }
}

/// How a turn ended, in the words a screen reader says it with.
pub fn end_label(reason: StopReason) -> &'static str {
    stop_label(reason)
        .or_else(|| stop_note(reason, false))
        .unwrap_or("notify.finished")
}

/// The last turn that ended here.
pub fn last_end(items: &[Item]) -> Option<(&str, StopReason)> {
    items.iter().rev().find_map(|item| match &item.kind {
        ItemKind::TurnEnd { stop_reason, .. } => Some((item.id.as_str(), *stop_reason)),
        _ => None,
    })
}

/// The sentence for a turn that ended without the answer one would expect, saying what can be
/// done about it.
pub fn stop_note(reason: StopReason, silent: bool) -> Option<&'static str> {
    match reason {
        StopReason::MaxTokens => Some("item.stopNote.max_tokens"),
        StopReason::Refusal => Some("item.stopNote.refusal"),
        StopReason::EndTurn if silent => Some("item.stopNote.empty"),
        _ => None,
    }
}

// --- history edits -------------------------------------------------------------------------------

/// Rejects the synthetic `acp:`/`replay:` turn ids.
pub fn is_native_turn_id(turn_id: Option<&str>) -> bool {
    turn_id.is_some_and(|id| {
        let id = id.trim();
        !id.is_empty() && !id.starts_with("acp:") && !id.starts_with("replay:")
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditAction {
    Rollback { turn_id: String },
    Fork { turn_id: String },
    NewThread,
}

/// A message that joined a running turn cannot be taken back alone, so only the one that opened
/// the turn can be edited. The oldest loaded turn may open on a page that is not loaded yet.
pub fn turn_openers(items: &[Item], has_more: bool) -> HashSet<String> {
    let mut opened: HashSet<&str> = HashSet::new();
    if has_more {
        opened.extend(items.first().and_then(|item| item.turn_id.as_deref()));
    }
    let mut openers = HashSet::new();
    for item in items {
        let (ItemKind::UserMessage { .. }, Some(turn)) = (&item.kind, item.turn_id.as_deref())
        else {
            continue;
        };
        if opened.insert(turn) {
            openers.insert(item.id.clone());
        }
    }
    openers
}

/// The edit each user message supports, by id.
pub fn edit_actions(
    items: &[Item],
    has_more: bool,
    can_rollback: bool,
    can_fork_at_turn: bool,
    last_user_message: Option<&str>,
) -> HashMap<String, EditAction> {
    let mut actions = HashMap::new();
    if can_rollback {
        if last_user_message.is_none() {
            return actions;
        }
        let openers = turn_openers(items, has_more);
        for item in items {
            if let Some(turn) = item.turn_id.as_ref().filter(|_| openers.contains(&item.id)) {
                actions.insert(
                    item.id.clone(),
                    EditAction::Rollback {
                        turn_id: turn.clone(),
                    },
                );
            }
        }
        return actions;
    }
    if !can_fork_at_turn {
        return actions;
    }
    let mut opened: HashSet<&str> = HashSet::new();
    if has_more {
        opened.extend(items.first().and_then(|item| item.turn_id.as_deref()));
    }
    let mut seen_conversation = has_more;
    let mut in_turn = has_more;
    let mut previous_fork: Option<String> = None;
    for item in items {
        match &item.kind {
            ItemKind::TurnEnd { stop_reason, .. } => {
                seen_conversation = true;
                in_turn = false;
                previous_fork = (!matches!(stop_reason, StopReason::Cancelled | StopReason::Error)
                    && is_native_turn_id(item.turn_id.as_deref()))
                .then(|| item.turn_id.clone())
                .flatten();
            }
            ItemKind::UserMessage { .. } => {
                let opens = match item.turn_id.as_deref() {
                    Some(turn) => !opened.contains(turn),
                    None => !in_turn,
                };
                if let Some(turn) = item.turn_id.as_deref() {
                    opened.insert(turn);
                }
                if opens {
                    if !seen_conversation {
                        actions.insert(item.id.clone(), EditAction::NewThread);
                    } else if let Some(turn) = previous_fork.clone() {
                        actions.insert(item.id.clone(), EditAction::Fork { turn_id: turn });
                    }
                }
                seen_conversation = true;
                in_turn = true;
                previous_fork = None;
            }
            ItemKind::Notice { .. } => {}
            _ => {
                seen_conversation = true;
                in_turn = true;
                previous_fork = None;
            }
        }
    }
    actions
}

// --- copied text ---------------------------------------------------------------------------------

fn code_span(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    if longest == 0 {
        return format!("`{text}`");
    }
    let fence = "`".repeat(longest + 1);
    format!("{fence} {text} {fence}")
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!("{name}="))? + name.len() + 1;
    let rest = &tag[at..];
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let body = &rest[1..];
    body.find(quote).map(|end| &body[..end])
}

/// `<ref_file file="a" lines="1-2"/>` as `a:1-2`.
fn ref_path(tag: &str) -> Option<String> {
    let path = attribute(tag, "file").or_else(|| attribute(tag, "path"))?;
    let lines = attribute(tag, "lines").or_else(|| attribute(tag, "line"));
    Some(match lines {
        Some(lines) => format!("{path}:{lines}"),
        None => path.to_owned(),
    })
}

/// Rewrites file references and citations outside code, for copied and exported text.
pub fn answer_markdown(text: &str) -> String {
    if !text.contains("<ref_") && !text.contains('\u{E200}') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<&str> = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if let Some(open) = fence {
            if trimmed.starts_with(open) {
                fence = None;
            }
            out.push_str(line);
            continue;
        }
        if let Some(mark) = ["```", "~~~"].into_iter().find(|m| trimmed.starts_with(m)) {
            fence = Some(mark);
            out.push_str(line);
            continue;
        }
        let mut rest = line;
        let mut in_code = false;
        while !rest.is_empty() {
            if rest.starts_with('`') {
                in_code = !in_code;
                out.push('`');
                rest = &rest[1..];
                continue;
            }
            if !in_code && (rest.starts_with("<ref_file") || rest.starts_with("<ref_snippet")) {
                if let Some(end) = rest.find('>') {
                    let tag = &rest[..=end];
                    match ref_path(tag) {
                        Some(path) => out.push_str(&code_span(&path)),
                        None => out.push_str(tag),
                    }
                    rest = &rest[end + 1..];
                    for close in ["</ref_file>", "</ref_snippet>"] {
                        rest = rest.strip_prefix(close).unwrap_or(rest);
                    }
                    continue;
                }
            }
            if !in_code && rest.starts_with('\u{E200}') {
                if let Some(end) = rest.find('\u{E201}') {
                    let body = &rest['\u{E200}'.len_utf8()..end];
                    let mut parts = body.split('\u{E202}');
                    let kind = parts.next().unwrap_or_default();
                    let values: Vec<&str> = parts.collect();
                    if kind == "cite" && !values.is_empty() {
                        out.push_str(&format!("[{}]", values.join(", ")));
                    } else if kind == "visualize" && !values.is_empty() {
                        out.push_str(&code_span(values[0]));
                    } else {
                        out.push_str(&rest[..end + '\u{E201}'.len_utf8()]);
                    }
                    rest = &rest[end + '\u{E201}'.len_utf8()..];
                    continue;
                }
            }
            let mut chars = rest.chars();
            if let Some(c) = chars.next() {
                out.push(c);
            }
            rest = chars.as_str();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item(id: &str, ordinal: u64, turn: &str, kind: Value) -> Item {
        let mut value = kind;
        value["id"] = id.into();
        value["ordinal"] = ordinal.into();
        value["ts"] = Value::Null;
        value["turnId"] = turn.into();
        serde_json::from_value(value).unwrap()
    }

    fn user(id: &str, turn: &str) -> Item {
        item(id, 1, turn, json!({"type": "user_message", "content": []}))
    }

    #[test]
    fn says_how_the_last_turn_ended() {
        let items = [
            end("e1", "t1"),
            user("u2", "t2"),
            end("e2", "t2"),
            user("u3", "t3"),
        ];
        assert_eq!(last_end(&items), Some(("e2", StopReason::EndTurn)));
        assert_eq!(last_end(&items[1..2]), None);
        assert_eq!(end_label(StopReason::EndTurn), "notify.finished");
        assert_eq!(end_label(StopReason::Cancelled), "item.stop.cancelled");
        assert_eq!(end_label(StopReason::MaxTokens), "item.stopNote.max_tokens");
    }

    fn end(id: &str, turn: &str) -> Item {
        item(
            id,
            1,
            turn,
            json!({"type": "turn_end", "stopReason": "end_turn", "usage": null,
                "durationMs": 1000, "run": {"model": null, "effort": null, "thinkingMs": null}}),
        )
    }

    // The fold rules mirror `turnFold.test.ts`.

    fn prompt(id: &str) -> Item {
        user(id, "t1")
    }

    fn reply_in(id: &str, turn: &str, text: &str, phase: Option<&str>) -> Item {
        let mut kind = json!({"type": "agent_message", "text": text, "streaming": false});
        if let Some(phase) = phase {
            kind["phase"] = phase.into();
        }
        item(id, 1, turn, kind)
    }

    fn reply(id: &str, text: &str) -> Item {
        reply_in(id, "t1", text, None)
    }

    fn thought(id: &str) -> Item {
        item(
            id,
            1,
            "t1",
            json!({"type": "reasoning", "text": "Thinking it over.", "streaming": false}),
        )
    }

    fn call_with(id: &str, turn: &str, kind: &str, status: &str, children: &[&str]) -> Item {
        item(
            id,
            1,
            turn,
            json!({"type": "tool_call", "callId": id, "kind": kind, "name": null,
                "title": format!("run {id}"), "status": status, "input": null, "output": null,
                "content": [], "locations": [], "childThreadIds": children}),
        )
    }

    fn call(id: &str) -> Item {
        call_with(id, "t1", "execute", "completed", &[])
    }

    fn stopped(id: &str, turn: &str, reason: &str) -> Item {
        item(
            id,
            1,
            turn,
            json!({"type": "turn_end", "stopReason": reason, "usage": null,
                "durationMs": 123_000, "run": {"model": null, "effort": null, "thinkingMs": null}}),
        )
    }

    fn done(id: &str) -> Item {
        stopped(id, "t1", "end_turn")
    }

    const LONG: &str =
        "I traced the problem to the sidebar. The project folder suffix uses its own \
        font size, so its baseline does not match the name. The pinned quick chat row also \
        squeezes its title behind the time label, which is why only two characters remain.";
    const SUBSTANTIAL: &str = "Here is what I found so far.\n\nThe config loader ignores the \
        override when the file is missing.";

    fn folds(items: &[Item], tail: TurnTail, expanded: &[&str]) -> Timeline {
        let expanded = expanded.iter().map(|id| (*id).to_owned()).collect();
        build(items, tail, false, &expanded)
    }

    fn settled(items: &[Item]) -> Timeline {
        folds(items, TurnTail::Settled, &[])
    }

    fn hidden(items: &[Item], tail: TurnTail, expanded: &[&str]) -> Vec<String> {
        let expanded = expanded.iter().map(|id| (*id).to_owned()).collect();
        let shown: Vec<&Item> = items.iter().collect();
        let at: Vec<usize> = (0..items.len()).collect();
        let (_, hidden) = segments(&shown, &at, tail, &expanded);
        items
            .iter()
            .filter(|item| hidden.contains(item.id.as_str()))
            .map(|item| item.id.clone())
            .collect()
    }

    /// Rows as short tags: `id`, `~id` muted, `[a b]` steps, `[a b]/5` capped steps, `fold(a b)`.
    fn shape(items: &[Item], timeline: &Timeline) -> Vec<String> {
        let ids = |at: &[usize]| {
            at.iter()
                .map(|&at| items[at].id.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        };
        timeline
            .segments
            .iter()
            .map(|segment| match segment {
                Segment::Item { at, muted } => {
                    format!("{}{}", if *muted { "~" } else { "" }, items[*at].id)
                }
                Segment::Steps { items, limit: None } => format!("[{}]", ids(items)),
                Segment::Steps {
                    items,
                    limit: Some(limit),
                } => format!("[{}]/{limit}", ids(items)),
                Segment::Fold { items, .. } => format!("fold({})", ids(items)),
            })
            .collect()
    }

    fn summary(timeline: &Timeline) -> FoldSummary {
        timeline
            .segments
            .iter()
            .find_map(|segment| match segment {
                Segment::Fold { summary, .. } => Some(summary.clone()),
                _ => None,
            })
            .unwrap()
    }

    /// The reported loss: reply A, eight tool calls with one failure, reply B.
    fn user_case() -> Vec<Item> {
        let mut items = vec![prompt("u"), reply("A", SUBSTANTIAL)];
        items.extend(["c1", "c2", "c3", "c4"].map(call));
        items.extend([
            call_with("r1", "t1", "read", "completed", &[]),
            call_with("r2", "t1", "read", "failed", &[]),
            call_with("e1", "t1", "edit", "completed", &[]),
            call_with("w1", "t1", "fetch", "completed", &[]),
            reply("B", "All done."),
            done("end"),
        ]);
        items
    }

    #[test]
    fn counts_cjk_and_fullwidth_characters_as_two_columns() {
        assert_eq!(display_columns("abc"), 3);
        assert_eq!(display_columns("中文，测试。"), 12);
        assert_eq!(display_columns("한글カナ"), 8);
    }

    #[test]
    fn narration_is_short_prose_in_english_and_chinese() {
        assert!(is_narration(
            "I'll check the configuration first, then run the tests."
        ));
        assert!(is_narration("我先看一下配置文件，然后运行测试。"));
        assert!(!is_narration(LONG));
        assert!(is_narration(&"测".repeat(100)));
        assert!(!is_narration(&"测".repeat(101)));
        assert!(is_narration(&"a".repeat(200)));
        assert!(!is_narration(&"a".repeat(201)));
    }

    #[test]
    fn narration_never_covers_block_markdown_or_paragraphs() {
        for text in [
            "## Plan",
            "Next:\n- read the file",
            "1. read the file",
            "| a | b |\n|---|---|",
            "a | b\n--- | ---",
            "Run this:\n```sh\nls\n```",
            "> from the log",
            "First.\n\nSecond.",
            "先说结论。\n\n再说原因。",
        ] {
            assert!(!is_narration(text), "{text:?}");
        }
    }

    #[test]
    fn keeps_a_substantial_reply_before_eight_tool_calls_and_folds_only_the_steps() {
        let items = user_case();
        let timeline = settled(&items);
        assert_eq!(
            shape(&items, &timeline),
            ["u", "A", "fold(c1 c2 c3 c4 r1 r2 e1 w1)", "B", "end"]
        );
        assert!(!hidden(&items, TurnTail::Settled, &[]).contains(&"A".to_owned()));
        assert_eq!(
            summary(&timeline),
            FoldSummary {
                duration_ms: Some(123_000),
                steps: 8,
                notes: 0,
                failed: 1,
            }
        );
        assert_eq!(timeline.last_turn_end.as_deref(), Some("end"));
    }

    #[test]
    fn keeps_a_short_answer_phase_before_later_work() {
        for phase in ["final_answer", "partial_answer"] {
            let items = vec![
                prompt("u"),
                reply_in("A", "t1", "Found it.", Some(phase)),
                call("c1"),
                call("c2"),
                reply("B", "Done."),
                done("end"),
            ];
            assert_eq!(
                shape(&items, &settled(&items)),
                ["u", "A", "fold(c1 c2)", "B", "end"]
            );
        }
    }

    #[test]
    fn folds_short_narration_between_steps_as_notes() {
        let items = vec![
            prompt("u"),
            reply("n1", "Let me look at the config."),
            thought("r"),
            call("c1"),
            reply("n2", "接下来运行测试。"),
            call("c2"),
            reply("B", "Done."),
            done("end"),
        ];
        let timeline = settled(&items);
        assert_eq!(
            shape(&items, &timeline),
            ["u", "fold(n1 r c1 n2 c2)", "B", "end"]
        );
        let summary = summary(&timeline);
        assert_eq!((summary.steps, summary.notes), (3, 2));
    }

    #[test]
    fn folds_commentary_however_long_but_never_the_last_reply() {
        let items = vec![
            prompt("u"),
            reply_in("n", "t1", LONG, Some("commentary")),
            call("c1"),
            reply_in("B", "t1", "Checking.", Some("commentary")),
            done("end"),
        ];
        assert_eq!(
            shape(&items, &settled(&items)),
            ["u", "fold(n c1)", "B", "end"]
        );
    }

    #[test]
    fn keeps_an_unphased_reply_that_no_work_follows() {
        let items = vec![
            prompt("u"),
            call("c1"),
            call("c2"),
            reply("A", "One."),
            reply("B", "Two."),
            done("end"),
        ];
        assert_eq!(
            shape(&items, &settled(&items)),
            ["u", "fold(c1 c2)", "A", "B", "end"]
        );
    }

    #[test]
    fn shows_an_opened_fold_in_its_original_order_with_muted_notes() {
        let items = vec![
            prompt("u"),
            call("c1"),
            reply("A", SUBSTANTIAL),
            reply("n", "Then the tests."),
            call("c2"),
            reply("B", "Done."),
            done("end"),
        ];
        assert_eq!(
            shape(&items, &settled(&items)),
            ["u", "fold(c1 n c2)", "A", "B", "end"]
        );
        assert_eq!(
            shape(&items, &folds(&items, TurnTail::Settled, &["fold:c2"])),
            ["u", "fold(c1 n c2)", "[c1]", "A", "~n", "[c2]", "B", "end"]
        );
        assert_eq!(
            hidden(&items, TurnTail::Settled, &["fold:c2"]),
            ["c1", "n", "c2"]
        );
    }

    #[test]
    fn leaves_a_lone_step_child_threads_and_warnings_in_place() {
        let lone = vec![prompt("u"), call("c1"), reply("B", "Done."), done("end")];
        assert_eq!(shape(&lone, &settled(&lone)), ["u", "[c1]", "B", "end"]);
        let items = vec![
            prompt("u"),
            call("c1"),
            call_with("child", "t1", "agent", "completed", &["codex:child"]),
            item(
                "warn",
                1,
                "t1",
                json!({"type": "notice", "level": "warning", "text": "Careful", "detail": null}),
            ),
            call("c2"),
            reply("B", "Done."),
            done("end"),
        ];
        assert_eq!(
            shape(&items, &settled(&items)),
            ["u", "fold(c1 c2)", "child", "warn", "B", "end"]
        );
    }

    #[test]
    fn folds_a_history_turn_that_closed_without_a_turn_end() {
        let items = vec![
            prompt("u"),
            call("c1"),
            call("c2"),
            reply("B", "Done."),
            user("u2", "t2"),
            reply_in("C", "t2", "Sure.", None),
        ];
        assert_eq!(
            shape(&items, &settled(&items)),
            ["u", "fold(c1 c2)", "B", "u2", "C"]
        );
        let first = &items[..4];
        assert_eq!(shape(first, &settled(first)), ["u", "fold(c1 c2)", "B"]);
        assert_eq!(
            shape(first, &folds(first, TurnTail::Error, &[])),
            ["u", "[c1 c2]", "B"]
        );
    }

    #[test]
    fn never_folds_a_turn_that_did_not_end_normally() {
        for reason in ["cancelled", "error", "max_tokens", "refusal"] {
            let mut items = vec![prompt("u"), reply("n", "Let me look.")];
            items.extend(["c1", "c2", "c3", "c4", "c5", "c6", "c7"].map(call));
            items.push(stopped("end", "t1", reason));
            assert_eq!(
                shape(&items, &settled(&items)),
                ["u", "~n", "[c1 c2 c3 c4 c5 c6 c7]", "end"]
            );
            assert!(hidden(&items, TurnTail::Settled, &[]).is_empty());
        }
    }

    #[test]
    fn keeps_every_step_of_a_running_turn_and_offers_the_latest_five() {
        let mut items = vec![prompt("u"), reply("n", "Let me look.")];
        items.extend(["c1", "c2", "c3", "c4", "c5", "c6"].map(call));
        let timeline = folds(&items, TurnTail::Running, &[]);
        assert_eq!(
            shape(&items, &timeline),
            ["u", "~n", "[c1 c2 c3 c4 c5 c6]/5"]
        );
        assert_eq!(earlier_steps(6, Some(LIVE_STEP_LIMIT)), 1);
        assert_eq!(earlier_steps(4, Some(LIVE_STEP_LIMIT)), 0);
        assert_eq!(earlier_steps(9, None), 0);
    }

    #[test]
    fn folds_earlier_turns_while_the_latest_runs() {
        let items = vec![
            prompt("u"),
            call("c1"),
            call("c2"),
            reply("B", "Done."),
            done("end"),
            user("u2", "t2"),
            call_with("d1", "t2", "execute", "completed", &[]),
        ];
        assert_eq!(
            shape(&items, &folds(&items, TurnTail::Running, &[])),
            ["u", "fold(c1 c2)", "B", "end", "u2", "[d1]/5"]
        );
    }

    #[test]
    fn keeps_the_turn_open_around_a_steer_whose_turn_is_not_yet_known() {
        let mut steer = prompt("steer");
        steer.turn_id = None;
        let items = vec![prompt("u"), call("c1"), call("c2"), steer, call("c3")];
        assert_eq!(
            shape(&items, &folds(&items, TurnTail::Running, &[])),
            ["u", "[c1 c2]/5", "steer", "[c3]/5"]
        );
    }

    #[test]
    fn folds_the_work_after_each_steer_below_that_steer() {
        let items = vec![
            prompt("u"),
            call("c1"),
            call_with("c2", "t1", "execute", "failed", &[]),
            prompt("s1"),
            prompt("s2"),
            reply("n", "Checking that too."),
            call("c3"),
            call("c4"),
            prompt("s3"),
            call("c5"),
            reply("B", "Done."),
            done("end"),
        ];
        let timeline = settled(&items);
        assert_eq!(
            shape(&items, &timeline),
            [
                "u",
                "fold(c1 c2)",
                "s1",
                "s2",
                "fold(n c3 c4)",
                "s3",
                "[c5]",
                "B",
                "end"
            ]
        );
        assert_eq!(
            hidden(&items, TurnTail::Settled, &[]),
            ["c1", "c2", "n", "c3", "c4"]
        );
        let times: Vec<_> = timeline
            .segments
            .iter()
            .filter_map(|segment| match segment {
                Segment::Fold { summary, .. } => Some((summary.duration_ms, summary.failed)),
                _ => None,
            })
            .collect();
        assert_eq!(times, [(Some(123_000), 1), (None, 0)]);
        let opened = folds(&items, TurnTail::Settled, &["fold:c4"]);
        assert!(shape(&items, &opened)
            .join(" ")
            .contains("fold(n c3 c4) ~n [c3 c4] s3"));
    }

    #[test]
    fn a_request_the_host_is_allowing_is_a_step_and_never_docked() {
        let mut request = item(
            "r",
            1,
            "t1",
            json!({"type": "request", "requestId": "r", "callId": null, "title": "Run?",
                "detail": null, "body": {"type": "permission", "options": []}, "blocking": true,
                "expiresAt": null, "resolution": null}),
        );
        assert!(is_pending_request(&request));
        let ItemKind::Request(inner) = &mut request.kind else {
            unreachable!()
        };
        inner.auto_allowed = true;
        assert!(!is_pending_request(&request) && is_log_row(&request) && is_step(&request));
        let items = vec![prompt("u"), request];
        let timeline = build(&items, TurnTail::Running, true, &HashSet::new());
        assert_eq!(shape(&items, &timeline), ["u", "[r]/5"]);
    }

    #[test]
    fn waits_for_a_history_turn_without_an_end_to_settle() {
        let items = vec![
            prompt("u"),
            call_with("c1", "t1", "execute", "in_progress", &[]),
            call("c2"),
            reply("B", "Done."),
        ];
        assert_eq!(shape(&items, &settled(&items)), ["u", "[c1 c2]", "B"]);
    }

    #[test]
    fn copies_every_reply_left_on_screen_in_order() {
        let items = user_case();
        assert_eq!(
            settled(&items).answers["end"],
            format!("{SUBSTANTIAL}\n\nAll done.")
        );
        let folded = vec![
            prompt("u"),
            reply("n", "Let me look."),
            call("c1"),
            reply("B", "Done."),
        ];
        let fallbacks = settled(&folded).fallbacks;
        assert_eq!(fallbacks.len(), 1);
        assert_eq!(fallbacks["B"], "Done.");
    }

    #[test]
    fn gives_a_history_turn_without_an_end_a_copy_footer() {
        let items = vec![
            user("u", "t"),
            reply_in("a", "t", "Answer", None),
            user("v", "s"),
        ];
        assert_eq!(settled(&items).fallbacks["a"], "Answer");
        assert!(working(&items).is_some());
    }

    #[test]
    fn spaces_a_fold_line_like_the_web() {
        let items = user_case();
        let timeline = settled(&items);
        let gaps: Vec<Gap> = (0..timeline.segments.len())
            .map(|row| {
                let previous = row.checked_sub(1).map(|at| &timeline.segments[at]);
                gap(&items, previous, &timeline.segments[row])
            })
            .collect();
        // u, A, fold, B, end
        assert_eq!(
            gaps,
            [Gap::None, Gap::Normal, Gap::Log, Gap::Log, Gap::Tight]
        );
    }

    #[test]
    fn shows_streaming_thought_until_the_reader_closes_it() {
        let open = |streaming, entries: &[&str]| {
            thought_open("r", streaming, &|key: &str| entries.contains(&key))
        };
        assert!(open(true, &[]));
        assert!(!open(false, &[]));
        assert!(open(false, &["r"]));
        assert!(!open(true, &["closed:r"]));
        assert_eq!(closed_thought_key("r"), "closed:r");
    }

    #[test]
    fn treats_awaiting_input_as_running_and_a_history_window_as_settled() {
        assert_eq!(
            TurnTail::of(ThreadStatus::AwaitingInput, false),
            TurnTail::Running
        );
        assert_eq!(TurnTail::of(ThreadStatus::Error, false), TurnTail::Error);
        assert_eq!(TurnTail::of(ThreadStatus::Running, true), TurnTail::Settled);
        assert_eq!(TurnTail::of(ThreadStatus::Idle, false), TurnTail::Settled);
    }

    #[test]
    fn unwraps_shells_and_names_edited_files() {
        assert_eq!(
            unwrap_shell(
                r#""C:\Program Files\PowerShell\7\pwsh.exe" -NoProfile -Command 'git status'"#
            ),
            "git status"
        );
        assert_eq!(unwrap_shell("bash -lc \"ls -la\""), "ls -la");
        assert_eq!(unwrap_shell("cargo test -c x"), "cargo test -c x");
    }

    #[test]
    fn counts_diff_lines_like_the_web() {
        let block = ToolContent::Diff {
            path: "a".into(),
            old_text: Some("a\nb\nc".into()),
            new_text: Some("a\nB\nc\nd".into()),
            unified: None,
        };
        assert_eq!(diff_stats(std::slice::from_ref(&block)), (2, 1));
        let unified = ToolContent::Diff {
            path: "a".into(),
            old_text: None,
            new_text: None,
            unified: Some("--- a\n+++ b\n@@ -1 +1 @@\n--- x\n+y\n c".into()),
        };
        assert_eq!(diff_stats(&[unified]), (1, 1));
    }

    #[test]
    fn numbers_lines_and_folds_what_did_not_change() {
        let block = |old: Option<String>, new: String, unified: Option<&str>| ToolContent::Diff {
            path: "a".into(),
            old_text: old,
            new_text: Some(new),
            unified: unified.map(str::to_owned),
        };
        let old: Vec<String> = (0..2100).map(|n| format!("line {n}")).collect();
        let mut new = old.clone();
        new[700] = "changed".into();
        let edit = block(Some(old.join("\n") + "\n"), new.join("\n") + "\n", None);
        assert_eq!(diff_stats(std::slice::from_ref(&edit)), (1, 1));
        let lines = diff_lines(&edit);
        let rows = diff_rows(&lines, &HashSet::new());
        assert_eq!(
            (rows.first(), rows.last()),
            (
                Some(&DiffRow::Fold {
                    start: 0,
                    count: 697
                }),
                Some(&DiffRow::Fold {
                    start: 705,
                    count: 1396
                })
            )
        );
        assert_eq!(rows.len(), 2 + 3 + 2 + 3);
        let opened = HashSet::from([0]);
        assert_eq!(diff_rows(&lines, &opened).len(), 700 + 2 + 3 + 1);

        let same = block(Some("a\nb".into()), "a\nb".into(), None);
        assert!(diff_lines(&same).is_empty());
        let numbers = |content: &ToolContent| -> Vec<(LineKind, Option<u32>)> {
            diff_lines(content)
                .iter()
                .map(|line| (line.kind, line.number))
                .collect()
        };
        assert_eq!(
            numbers(&block(None, "one\ntwo\n".into(), None)),
            [(LineKind::Add, Some(1)), (LineKind::Add, Some(2))]
        );
        let unified = "@@ -7,2 +9,2 @@ fn a()\n kept\n-old\n+new\n\\ No newline at end of file\n";
        assert_eq!(
            numbers(&block(None, String::new(), Some(unified))),
            [
                (LineKind::Hunk, None),
                (LineKind::Context, Some(9)),
                (LineKind::Del, Some(8)),
                (LineKind::Add, Some(10)),
                (LineKind::Ending, None),
            ]
        );
    }

    #[test]
    fn previews_the_newest_sentence_while_thinking() {
        assert_eq!(reasoning_preview("**a**\n\nb  c", false), "a b c");
        assert_eq!(reasoning_preview("**Plan**\nrest", true), "Plan");
        assert_eq!(
            reasoning_preview("First sentence here. And the second one is here", true),
            "And the second one is here"
        );
    }

    #[test]
    fn offers_the_edit_each_agent_supports() {
        let items = vec![user("u", "t"), end("e", "t"), user("v", "s")];
        let forks = edit_actions(&items, false, false, true, None);
        assert_eq!(forks["u"], EditAction::NewThread);
        assert_eq!(
            forks["v"],
            EditAction::Fork {
                turn_id: "t".into()
            }
        );
        let rollbacks = edit_actions(&items, false, true, false, Some("v"));
        assert_eq!(
            rollbacks["v"],
            EditAction::Rollback {
                turn_id: "s".into()
            }
        );
    }

    #[test]
    fn rewrites_references_outside_code_only() {
        assert_eq!(
            answer_markdown(
                "see <ref_file file=\"a.rs\" lines=\"1-2\"/> and `<ref_file file=\"b\"/>`"
            ),
            "see `a.rs:1-2` and `<ref_file file=\"b\"/>`"
        );
        assert_eq!(
            answer_markdown("x \u{E200}cite\u{E202}s1\u{E201}"),
            "x [s1]"
        );
    }
}

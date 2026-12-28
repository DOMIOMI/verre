//! How a thread's items become timeline rows, ported from `apps/web/src/components/chat`:
//! `Timeline.tsx`, `Items.tsx`, `diffLines.ts`, `subagent.ts`, `turnMeta.ts`, `historyEdit.ts`.

use std::collections::{HashMap, HashSet};
use std::{
    cell::RefCell,
    hash::{DefaultHasher, Hash, Hasher},
};

use serde_json::Value;
use verre_proto::{
    Item, ItemKind, NoticeLevel, StopReason, ToolCall, ToolContent, ToolKind, ToolStatus,
};

// --- diffs ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Add,
    Del,
    Context,
    Hunk,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub text: String,
}

fn line(kind: LineKind, text: &str) -> DiffLine {
    DiffLine {
        kind,
        text: text.to_owned(),
    }
}

fn parse_unified(unified: &str) -> Vec<DiffLine> {
    let lines: Vec<&str> = unified.split('\n').collect();
    if !lines.iter().any(|l| l.starts_with("@@")) {
        return lines.iter().map(|l| line(LineKind::Add, l)).collect();
    }
    let mut out = Vec::new();
    // Inside a hunk "--- " is a deleted line that begins with "-- ", such as a SQL comment.
    let mut in_hunk = false;
    for l in lines {
        if l.starts_with("diff --git") {
            in_hunk = false;
        } else if l.starts_with("@@") {
            in_hunk = true;
            out.push(line(LineKind::Hunk, l));
        } else if !in_hunk
            && (l.starts_with("--- ") || l.starts_with("+++ ") || l.starts_with("index "))
        {
            continue;
        } else if let Some(rest) = l.strip_prefix('+') {
            out.push(line(LineKind::Add, rest));
        } else if let Some(rest) = l.strip_prefix('-') {
            out.push(line(LineKind::Del, rest));
        } else {
            out.push(line(LineKind::Context, l.strip_prefix(' ').unwrap_or(l)));
        }
    }
    out
}

fn line_diff(old: &str, new: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = old.split('\n').collect();
    let b: Vec<&str> = new.split('\n').collect();
    if a.len().saturating_mul(b.len()) > 4_000_000 {
        return a
            .iter()
            .map(|l| line(LineKind::Del, l))
            .chain(b.iter().map(|l| line(LineKind::Add, l)))
            .collect();
    }
    let width = b.len() + 1;
    let mut table = vec![0u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            table[i * width + j] = if a[i] == b[j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            out.push(line(LineKind::Context, a[i]));
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
            out.push(line(LineKind::Del, a[i]));
            i += 1;
        } else {
            out.push(line(LineKind::Add, b[j]));
            j += 1;
        }
    }
    out.extend(a[i..].iter().map(|l| line(LineKind::Del, l)));
    out.extend(b[j..].iter().map(|l| line(LineKind::Add, l)));
    out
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
        None => new.split('\n').map(|l| line(LineKind::Add, l)).collect(),
        Some(old) => line_diff(old, new),
    }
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
    let lines = diff_lines(block);
    let count = |kind: LineKind| lines.iter().filter(|line| line.kind == kind).count() as u64;
    let found = (count(LineKind::Add), count(LineKind::Del));
    COUNTED.with_borrow_mut(|counted| {
        if counted.len() >= 1000 {
            counted.clear();
        }
        counted.insert(key, found);
    });
    found
}

/// Added and removed lines, also from bodies a history page left out.
pub fn diff_stats(content: &[ToolContent]) -> (u64, u64) {
    let (mut added, mut removed) = (0u64, 0u64);
    for block in content {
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
    let paths: Vec<&str> = call
        .content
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

pub fn omitted(call: &ToolCall) -> Option<(&[verre_proto::ToolFileStats], Option<i32>, bool)> {
    match call.content.first() {
        Some(ToolContent::Omitted {
            files,
            exit_code,
            subagent,
        }) => Some((files, *exit_code, *subagent)),
        _ => None,
    }
}

fn shown_step(item: &Item) -> bool {
    match &item.kind {
        ItemKind::AgentMessage { text, .. } | ItemKind::Reasoning { text, .. } => {
            !text.trim().is_empty()
        }
        ItemKind::ToolCall(_) | ItemKind::Notice { .. } => true,
        _ => false,
    }
}

/// The steps of a subagent nested inside this call. `None` when the call is not such a subagent;
/// empty when it has nothing to show yet or its steps were left out of the history page.
pub fn subagent_items(call: &ToolCall, ordinal: u64) -> Option<Vec<Item>> {
    if let Some((_, _, subagent)) = omitted(call) {
        return subagent.then(Vec::new);
    }
    let nested = call.output.as_ref()?.get("subagentItems")?.as_array()?;
    if nested.is_empty() {
        return None;
    }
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

fn has_subagent(call: &ToolCall) -> bool {
    if let Some((_, _, subagent)) = omitted(call) {
        return subagent;
    }
    call.output
        .as_ref()
        .and_then(|o| o.get("subagentItems"))
        .and_then(Value::as_array)
        .is_some_and(|steps| !steps.is_empty())
}

/// One line on what the subagent did last.
pub fn subagent_activity(items: &[Item]) -> String {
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

// --- rows ----------------------------------------------------------------------------------------

pub fn is_pending_request(item: &Item) -> bool {
    matches!(&item.kind, ItemKind::Request(request) if request.resolution.is_none())
}

/// Rows drawn as compact log lines.
pub fn is_log_row(item: &Item) -> bool {
    match &item.kind {
        ItemKind::Reasoning { .. } | ItemKind::ToolCall(_) | ItemKind::Notice { .. } => true,
        ItemKind::Request(request) => request.resolution.is_some(),
        _ => false,
    }
}

fn is_startup_notice(text: &str) -> bool {
    text.contains("unrecognized configuration setting")
        || text.contains("Under-development features enabled:")
        || text.contains("suppress_unstable_features_warning")
}

fn turn_spans(items: &[&Item]) -> Vec<Vec<usize>> {
    let mut spans = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut current = Vec::new();
    for (at, item) in items.iter().enumerate() {
        if matches!(item.kind, ItemKind::UserMessage { .. }) {
            let opens = item.turn_id.as_deref().is_none_or(|id| !seen.contains(id));
            if let Some(id) = &item.turn_id {
                seen.insert(id);
            }
            if opens && !current.is_empty() {
                spans.push(std::mem::take(&mut current));
            }
            current.push(at);
        } else {
            current.push(at);
            if matches!(item.kind, ItemKind::TurnEnd { .. }) {
                spans.push(std::mem::take(&mut current));
            }
        }
    }
    if !current.is_empty() {
        spans.push(current);
    }
    spans
}

/// Intermediate narration superseded by later work in the same turn. While a turn runs its
/// narration stays as progress; it folds once the turn has ended.
fn folded_preambles<'a>(items: &[&'a Item], running: bool) -> HashSet<&'a str> {
    let mut folded = HashSet::new();
    let spans = turn_spans(items);
    for (s, span) in spans.iter().enumerate() {
        let ended = span
            .iter()
            .any(|&i| matches!(items[i].kind, ItemKind::TurnEnd { .. }));
        if running && s == spans.len() - 1 && !ended {
            continue;
        }
        let mut last_message = None;
        let mut last_work = None;
        for (at, &i) in span.iter().enumerate() {
            match &items[i].kind {
                ItemKind::AgentMessage { text, streaming }
                    if *streaming || !text.trim().is_empty() =>
                {
                    last_message = Some(at)
                }
                ItemKind::Reasoning { .. } | ItemKind::ToolCall(_) => last_work = Some(at),
                _ => {}
            }
        }
        for (at, &i) in span.iter().enumerate() {
            if let ItemKind::AgentMessage {
                streaming: false, ..
            } = items[i].kind
            {
                if last_work.is_some_and(|work| at < work) && last_message.is_some_and(|m| at < m) {
                    folded.insert(items[i].id.as_str());
                }
            }
        }
    }
    folded
}

fn foldable(item: &Item, preambles: &HashSet<&str>) -> bool {
    match &item.kind {
        ItemKind::AgentMessage { .. } => preambles.contains(item.id.as_str()),
        ItemKind::Reasoning { .. } => true,
        ItemKind::ToolCall(call) => call.child_thread_ids.is_empty() && !has_subagent(call),
        ItemKind::Notice { level, text, .. } => {
            *level == NoticeLevel::Info
                || (*level == NoticeLevel::Warning && is_startup_notice(text))
        }
        ItemKind::Request(request) => request.resolution.is_some(),
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// Index into the items.
    Item(usize),
    /// Consecutive foldable items.
    Group {
        items: Vec<usize>,
        /// The latest step stays visible while the turn runs.
        live: bool,
    },
}

impl Segment {
    pub fn first(&self) -> usize {
        match self {
            Segment::Item(i) => *i,
            Segment::Group { items, .. } => items[0],
        }
    }

    pub fn last(&self) -> usize {
        match self {
            Segment::Item(i) => *i,
            Segment::Group { items, .. } => *items.last().unwrap_or(&0),
        }
    }

    pub fn contains(&self, at: usize) -> bool {
        match self {
            Segment::Item(i) => *i == at,
            Segment::Group { items, .. } => items.binary_search(&at).is_ok(),
        }
    }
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
    let before = &items[previous.last()];
    let item = &items[current.first()];
    let turn_end = |item: &Item| matches!(item.kind, ItemKind::TurnEnd { .. });
    if turn_end(item) {
        return Gap::Tight;
    }
    if turn_end(before) || matches!(item.kind, ItemKind::UserMessage { .. }) {
        return Gap::Turn;
    }
    let previous_log = matches!(previous, Segment::Group { .. }) || is_log_row(before);
    let current_log = matches!(current, Segment::Group { .. }) || is_log_row(item);
    match (previous_log, current_log) {
        (true, true) => Gap::None,
        (false, false) => Gap::Normal,
        _ => Gap::Log,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnMeta {
    pub started_at: Option<i64>,
    /// Ran with another model or effort than the turn before.
    pub changed: bool,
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

fn answers(
    items: &[Item],
    running: bool,
    preambles: &HashSet<&str>,
) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut ends = HashMap::new();
    let mut fallbacks = HashMap::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut texts: Vec<String> = Vec::new();
    let mut last: Option<&str> = None;
    let mut busy = false;
    let mut close =
        |texts: &mut Vec<String>, last: &mut Option<&str>, busy: &mut bool, end: bool| {
            if let Some(id) = last.take() {
                if !texts.is_empty() && !*busy && !(end && running) {
                    fallbacks.insert(id.to_owned(), texts.join("\n\n"));
                }
            }
            texts.clear();
            *busy = false;
        };
    for item in items {
        match &item.kind {
            ItemKind::UserMessage { .. } => {
                let opens = item.turn_id.as_deref().is_none_or(|id| !seen.contains(id));
                if let Some(id) = &item.turn_id {
                    seen.insert(id);
                }
                if opens {
                    close(&mut texts, &mut last, &mut busy, false);
                }
            }
            ItemKind::TurnEnd { .. } => {
                ends.insert(item.id.clone(), texts.join("\n\n"));
                texts.clear();
                last = None;
                busy = false;
            }
            kind => {
                busy |= unsettled(item);
                if let ItemKind::AgentMessage {
                    text,
                    streaming: false,
                } = kind
                {
                    if !preambles.contains(item.id.as_str()) && !text.trim().is_empty() {
                        texts.push(answer_markdown(text));
                        last = Some(&item.id);
                    }
                }
            }
        }
    }
    close(&mut texts, &mut last, &mut busy, true);
    (ends, fallbacks)
}

fn turn_meta(items: &[Item]) -> HashMap<String, TurnMeta> {
    let mut meta = HashMap::new();
    let mut started_at = None;
    let (mut model, mut effort): (Option<&str>, Option<&str>) = (None, None);
    for item in items {
        if matches!(item.kind, ItemKind::UserMessage { .. }) {
            started_at = started_at.or(item.ts);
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
            },
        );
        model = run.model.as_deref().or(model);
        effort = run.effort.as_deref().or(effort);
    }
    meta
}

/// Folds every loaded item into rows once, so a row never depends on where the window starts.
/// `dock_requests` hides unanswered requests, which the composer area shows instead.
pub fn build(items: &[Item], running: bool, dock_requests: bool) -> Timeline {
    let mut index = Vec::with_capacity(items.len());
    let visible: Vec<&Item> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| match &item.kind {
            ItemKind::AgentMessage { text, streaming }
            | ItemKind::Reasoning { text, streaming } => *streaming || !text.trim().is_empty(),
            _ => !(dock_requests && is_pending_request(item)),
        })
        .map(|(at, item)| {
            index.push(at);
            item
        })
        .collect();
    let preambles = folded_preambles(&visible, running);
    let mut segments: Vec<Segment> = Vec::new();
    for (position, item) in visible.iter().enumerate() {
        let at = index[position];
        if !foldable(item, &preambles) {
            segments.push(Segment::Item(at));
        } else if let Some(Segment::Group { items, .. }) = segments.last_mut() {
            items.push(at);
        } else {
            segments.push(Segment::Group {
                items: vec![at],
                live: false,
            });
        }
    }
    if running {
        // Only a steer in the same turn may follow a live group.
        for position in (0..segments.len()).rev() {
            if let Segment::Group { items: group, .. } = &segments[position] {
                let turn = items[*group.last().unwrap_or(&0)].turn_id.clone();
                let is_live = segments[position + 1..].iter().all(|entry| match entry {
                    Segment::Item(i) => {
                        matches!(items[*i].kind, ItemKind::UserMessage { .. })
                            && turn.is_some()
                            && items[*i].turn_id == turn
                    }
                    Segment::Group { .. } => false,
                });
                if let Segment::Group { live, .. } = &mut segments[position] {
                    *live = is_live;
                }
                break;
            }
            if let Segment::Item(i) = &segments[position] {
                if !matches!(items[*i].kind, ItemKind::UserMessage { .. }) {
                    break;
                }
            }
        }
    }
    let (answers, fallbacks) = answers(items, running, &preambles);
    let last_turn_end = segments.iter().rev().find_map(|segment| match segment {
        Segment::Item(i) if matches!(items[*i].kind, ItemKind::TurnEnd { .. }) => {
            Some(items[*i].id.clone())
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

/// Counts for a finished group's summary line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkSummary {
    pub steps: usize,
    pub failed: usize,
    pub read: usize,
    pub edited: usize,
    pub added: u64,
    pub removed: u64,
    pub commands: usize,
    pub web: usize,
}

pub fn work_summary<'a>(items: impl Iterator<Item = &'a Item>) -> WorkSummary {
    let mut summary = WorkSummary::default();
    for item in items {
        summary.steps += 1;
        let ItemKind::ToolCall(call) = &item.kind else {
            continue;
        };
        if call.status == ToolStatus::Failed {
            summary.failed += 1;
        }
        match call.kind {
            ToolKind::Read | ToolKind::Search => summary.read += 1,
            ToolKind::Edit | ToolKind::Delete | ToolKind::Move => {
                summary.edited += 1;
                let (added, removed) = diff_stats(&call.content);
                summary.added += added;
                summary.removed += removed;
            }
            ToolKind::Execute => summary.commands += 1,
            ToolKind::Fetch | ToolKind::Mcp => summary.web += 1,
            _ => {}
        }
    }
    summary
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

pub fn stop_label(reason: StopReason) -> Option<&'static str> {
    match reason {
        StopReason::EndTurn => None,
        StopReason::Cancelled => Some("item.stop.cancelled"),
        StopReason::MaxTokens => Some("item.stop.max_tokens"),
        StopReason::Refusal => Some("item.stop.refusal"),
        StopReason::Error => Some("item.stop.error"),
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

    fn agent(id: &str, turn: &str, text: &str) -> Item {
        item(
            id,
            1,
            turn,
            json!({"type": "agent_message", "text": text, "streaming": false}),
        )
    }

    fn tool(id: &str, turn: &str, kind: &str, status: &str) -> Item {
        item(
            id,
            1,
            turn,
            json!({"type": "tool_call", "callId": id, "kind": kind, "name": null, "title": id,
                "status": status, "input": null, "output": null, "content": [], "locations": [],
                "childThreadIds": []}),
        )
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

    #[test]
    fn narration_folds_into_the_work_group_once_the_turn_ends() {
        let items = vec![
            user("u", "t"),
            agent("a1", "t", "Looking."),
            tool("r", "t", "read", "completed"),
            tool("x", "t", "execute", "failed"),
            agent("a2", "t", "Done."),
            end("e", "t"),
        ];
        let timeline = build(&items, false, false);
        assert_eq!(
            timeline.segments,
            [
                Segment::Item(0),
                Segment::Group {
                    items: vec![1, 2, 3],
                    live: false
                },
                Segment::Item(4),
                Segment::Item(5),
            ]
        );
        assert_eq!(timeline.answers["e"], "Done.");
        let summary = work_summary([1, 2, 3].iter().map(|&i| &items[i]));
        assert_eq!(
            (
                summary.steps,
                summary.failed,
                summary.read,
                summary.commands
            ),
            (3, 1, 1, 1)
        );
        assert_eq!(timeline.last_turn_end.as_deref(), Some("e"));
    }

    #[test]
    fn narration_stays_while_the_turn_runs_and_the_latest_group_is_live() {
        let items = vec![
            user("u", "t"),
            agent("a1", "t", "Looking."),
            tool("r", "t", "read", "in_progress"),
            user("steer", "t"),
        ];
        let timeline = build(&items, true, false);
        assert_eq!(
            timeline.segments,
            [
                Segment::Item(0),
                Segment::Item(1),
                Segment::Group {
                    items: vec![2],
                    live: true
                },
                Segment::Item(3),
            ]
        );
        assert!(working(&items).is_none());
    }

    #[test]
    fn history_without_turn_ends_gets_a_copy_footer() {
        let items = vec![user("u", "t"), agent("a", "t", "Answer"), user("v", "s")];
        let timeline = build(&items, false, false);
        assert_eq!(timeline.fallbacks["a"], "Answer");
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

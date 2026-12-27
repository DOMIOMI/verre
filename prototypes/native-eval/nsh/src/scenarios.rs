//! Scripted scenarios, driven from inside the app (no OS input).

use std::time::{Duration, Instant};

use eval_common::{self as eval, Args, Scenario, Value, data, json};
use nsh_core::{FpsMode, element::desktop, prelude::*};

use crate::{Chat, FPS_LINES, Selected, window_input};

async fn frames(count: usize) {
    for _ in 0..count {
        next_frame().await;
    }
}

async fn sleep(duration: Duration) {
    timer(duration).await;
}

/// Window coordinates and size of an element, in points.
async fn rect(element: ElementRef) -> Option<(f32, f32, f32, f32)> {
    let m = element.measure().await?;
    Some((
        m.page.x.0,
        m.page.y.0,
        m.frame.size.width.0,
        m.frame.size.height.0,
    ))
}

fn cell(chat: &Chat, ix: usize) -> Option<ElementRef> {
    chat.cells.with(|cells| {
        cells
            .iter()
            .find(|(row, _)| row.get_untracked() == ix)
            .map(|(_, element)| *element)
    })
}

/// The index and offset where the viewport starts.
async fn position(chat: &Chat) -> Option<(usize, f32)> {
    let p = chat.list.measure_scroll_position().await?;
    Some((p.index as usize, p.offset.0))
}

pub async fn run(chat: Chat, args: Args) {
    // First content: the newest rows are laid out, then presented.
    let last = chat.rows.len() - 1;
    for _ in 0..600 {
        next_frame().await;
        if let Some(element) = cell(&chat, last) {
            if rect(element).await.is_some_and(|r| r.3 > 0.0) {
                break;
            }
        }
    }
    eval::emit(
        &args,
        "first_frame",
        json!({ "ms": eval::process_age_ms() }),
    );
    frames(2).await;
    eval::emit(
        &args,
        "first_content",
        json!({ "ms": eval::process_age_ms() }),
    );

    match args.scenario {
        Scenario::Idle => {
            if let Some(ix) = args.at {
                jump_to(&chat, ix, true).await;
            }
        }
        Scenario::Big | Scenario::Scroll => {
            sleep(Duration::from_secs(1)).await;
            // The single message scrolls slower so the run lasts seconds.
            let step = if args.scenario == Scenario::Big {
                40.0
            } else {
                400.0
            };
            let result = scroll_to_top(&chat, step).await;
            eval::emit(&args, "scroll", result);
        }
        Scenario::Stream => {
            sleep(Duration::from_secs(1)).await;
            stream(&chat, &args).await;
        }
        Scenario::Select => {
            sleep(Duration::from_millis(500)).await;
            select(&chat, &args).await;
        }
    }
    eval::emit(&args, "settled", json!({ "ms": eval::process_age_ms() }));
    // Scripted runs exit; a launch without flags stays open.
    if args.hold > 0 || args.scenario != Scenario::Idle {
        sleep(Duration::from_secs(args.hold)).await;
        desktop::quit();
    }
}

fn start_recording() {
    if let Ok(mut lines) = FPS_LINES.lock() {
        lines.clear();
    }
    set_fps_enabled(true);
    set_fps_mode(FpsMode::Hidden);
}

/// Aggregates the monitor's per-second lines: frames shown, main-thread time
/// per shown frame and the gap between shown frames. Only whole seconds
/// inside the run count: a line that reaches past it would include idle gaps.
fn stop_recording() -> Value {
    set_fps_enabled(false);
    let lines = FPS_LINES.lock().map(|l| l.clone()).unwrap_or_default();
    let quad = |line: &str, key: &str| -> Option<[f64; 4]> {
        let rest = line.split(&format!(" {key} ")).nth(1)?;
        let mut values = rest.split_whitespace().next()?.split('/').map(str::parse);
        Some([
            values.next()?.ok()?,
            values.next()?.ok()?,
            values.next()?.ok()?,
            values.next()?.ok()?,
        ])
    };
    let mut frames = 0.0;
    let (mut work, mut gap) = (Vec::new(), Vec::new());
    for line in &lines {
        let shown: f64 = line
            .strip_prefix("fps ")
            .and_then(|l| l.split('/').next())
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        if shown < 1.0 {
            continue;
        }
        frames += shown;
        work.extend(quad(line, "frame"));
        gap.extend(quad(line, "gap"));
    }
    let combine = |samples: &[[f64; 4]]| {
        let median = |i: usize| {
            let mut v: Vec<f64> = samples.iter().map(|s| s[i]).collect();
            v.sort_by(f64::total_cmp);
            v.get(v.len() / 2).copied()
        };
        json!({
            "medianOfSecondP50": median(1),
            "medianOfSecondP95": median(2),
            "max": samples.iter().map(|s| s[3]).fold(0.0, f64::max),
        })
    };
    json!({
        "monitorSeconds": lines.len(),
        "presentedFrames": frames,
        "mainThreadMsPerFrame": combine(&work),
        "frameGapMs": combine(&gap),
        "monitorLines": lines,
    })
}

async fn viewport(chat: &Chat) -> Value {
    rect(chat.list)
        .await
        .map_or(Value::Null, |r| json!([r.2, r.3]))
}

async fn scroll_to_top(chat: &Chat, step: f32) -> Value {
    let Some(hwnd) = window_input::window() else {
        return json!({ "error": "no window" });
    };
    let size = viewport(chat).await;
    let centre = rect(chat.list)
        .await
        .map_or((500.0, 300.0), |r| (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0));
    // One notch first, so the list reports where it is.
    window_input::wheel(hwnd, centre, 1, false);
    frames(20).await;
    start_recording();
    let cpu = eval::process_cpu_ms();
    let started = Instant::now();
    let mut steps = 0u32;
    let mut stalled = 0u32;
    let mut previous = f32::NAN;
    loop {
        let Some((offset, _, _)) = chat.scroll.with(|s| *s) else {
            break;
        };
        if let Some((index, into)) = position(chat).await {
            if index == 0 && into <= 0.5 {
                break;
            }
        }
        stalled = if offset == previous { stalled + 1 } else { 0 };
        previous = offset;
        chat.list
            .scroll_to_offset(px((offset - step).max(0.0)), false);
        next_frame().await;
        steps += 1;
        if steps > 200_000 || stalled > 500 {
            break;
        }
    }
    let seconds = started.elapsed().as_secs_f64();
    let cpu = eval::process_cpu_ms() - cpu;
    let mut result = stop_recording();
    result["processCpuMs"] = json!(cpu);
    result["viewport"] = size;
    result["seconds"] = json!(seconds);
    result["steps"] = json!(steps);
    result["stepPx"] = json!(step);
    result["rowsRendered"] = json!(chat.bound.with(|b| b.len()));
    result["rows"] = json!(chat.rows.len());
    result["endPosition"] = json!(position(chat).await);
    result
}

/// How far the newest row ends from where it ends when pinned.
async fn tail_gap(chat: &Chat) -> Option<f32> {
    let row = rect(cell(chat, chat.rows.len() - 1)?).await?;
    let list = rect(chat.list).await?;
    // The row's own bottom padding (8 pt) sits below the measured container.
    Some(((list.1 + list.3) - (row.1 + row.3) - 8.0).abs())
}

fn append(chat: &Chat, chunk: &str) {
    chat.rows[chat.rows.len() - 1]
        .text
        .update(|t| t.push_str(chunk));
}

async fn stream(chat: &Chat, args: &Args) {
    let Some(hwnd) = window_input::window() else {
        return;
    };
    let chunks = data::stream_chunks(1000);
    let tick = Duration::from_millis(25);
    chat.streaming.set(true);
    let size = viewport(chat).await;
    start_recording();
    let cpu = eval::process_cpu_ms();
    let began = Instant::now();
    let mut max_gap = 0f32;
    let mut gap_over_1px = 0u32;
    for (i, chunk) in chunks[..800].iter().enumerate() {
        let due = tick * i as u32;
        if let Some(wait) = due.checked_sub(began.elapsed()) {
            sleep(wait).await;
        }
        // The previous chunk's layout, before this one is applied.
        if let Some(gap) = tail_gap(chat).await {
            max_gap = max_gap.max(gap);
            gap_over_1px += u32::from(gap > 1.0);
        }
        append(chat, chunk);
    }
    frames(10).await;
    let final_gap = tail_gap(chat).await;
    let seconds = began.elapsed().as_secs_f64();
    let cpu = eval::process_cpu_ms() - cpu;
    let mut result = stop_recording();
    result["processCpuMs"] = json!(cpu);
    result["viewport"] = size;
    result["seconds"] = json!(seconds);
    result["chunks"] = json!(800);
    result["pinned"] = json!({
        "maxGapPx": max_gap,
        "samplesOver1px": gap_over_1px,
        "finalGapPx": final_gap,
    });

    // Scrolled up with the wheel, as a reader would.
    let centre = rect(chat.list)
        .await
        .map_or((500.0, 300.0), |r| (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0));
    window_input::wheel(hwnd, centre, 30, false);
    sleep(Duration::from_secs(1)).await;
    let anchor = position(chat).await;
    let began = Instant::now();
    for (i, chunk) in chunks[800..].iter().enumerate() {
        let due = tick * i as u32;
        if let Some(wait) = due.checked_sub(began.elapsed()) {
            sleep(wait).await;
        }
        append(chat, chunk);
    }
    frames(30).await;
    let after = position(chat).await;
    if let (Some(a), Some(b)) = (anchor, after) {
        result["scrolledUp"] = json!({
            "chunks": 200,
            "before": { "item": a.0, "offset": a.1 },
            "after": { "item": b.0, "offset": b.1 },
            "moved": a.0 != b.0 || (a.1 - b.1).abs() > 0.5,
        });
    }
    chat.streaming.set(false);
    eval::emit(args, "stream", result);
}

/// The first character of row `ix`'s Markdown.
async fn start_of(chat: &Chat, ix: usize) -> Option<(f32, f32)> {
    let r = rect(cell(chat, ix)?).await?;
    let list = rect(chat.list).await?;
    let point = (r.0 + 1.0, r.1 + 9.0);
    (point.1 > list.1 && point.1 < list.1 + list.3).then_some(point)
}

/// Past the last character of row `ix`'s Markdown.
async fn end_of(chat: &Chat, ix: usize) -> Option<(f32, f32)> {
    let r = rect(cell(chat, ix)?).await?;
    let list = rect(chat.list).await?;
    let point = (r.0 + r.2 - 2.0, r.1 + r.3 - 6.0);
    (point.1 > list.1 && point.1 < list.1 + list.3).then_some(point)
}

fn selected(chat: &Chat) -> Selected {
    chat.selection.with(|s| s.clone())
}

async fn clear(chat: &Chat) {
    chat.list.clear_selection();
    chat.selection.with(|s| *s = Selected::default());
    frames(5).await;
}

async fn jump_to(chat: &Chat, ix: usize, at_top: bool) {
    let position = if at_top { 0.0 } else { 1.0 };
    chat.list
        .scroll_to_index(ix as u32, percentage(position), px(0.0), false);
    sleep(Duration::from_millis(400)).await;
}

/// Wheels down, dragging along when the button is held, until the end of row
/// `ix` shows.
async fn reveal_end(
    chat: &Chat,
    hwnd: windows_sys::Win32::Foundation::HWND,
    ix: usize,
    drag_at: Option<(f32, f32)>,
    mut trace: Option<&mut Vec<usize>>,
) -> Option<(f32, f32)> {
    let centre = rect(chat.list)
        .await
        .map_or((500.0, 300.0), |r| (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0));
    for _ in 0..3000 {
        if let Some(point) = end_of(chat, ix).await {
            return Some(point);
        }
        // Five notches: about 0.4 of the viewport.
        window_input::wheel(hwnd, drag_at.unwrap_or(centre), -5, drag_at.is_some());
        frames(8).await;
        sleep(Duration::from_millis(30)).await;
        if let Some(at) = drag_at {
            window_input::drag(hwnd, at);
            frames(3).await;
            if let Some(trace) = trace.as_deref_mut() {
                trace.push(selected(chat).text.len());
            }
        }
    }
    None
}

fn endpoints(s: &Selected) -> Value {
    json!({
        "anchor": s.anchor.as_ref().map(|(k, o)| json!({ "key": k, "offset": o })),
        "focus": s.focus.as_ref().map(|(k, o)| json!({ "key": k, "offset": o })),
    })
}

async fn select(chat: &Chat, args: &Args) {
    let Some(hwnd) = window_input::window() else {
        eval::emit(args, "select", json!({ "error": "no window" }));
        return;
    };
    let (first, last) = args.range;
    let messages = chat.sources.clone();
    let lf = messages[first..=last]
        .iter()
        .map(|m| m.markdown.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let blank = data::expected_selection(&messages, first, last);
    let mut result = json!({
        "first": first,
        "last": last,
        "messages": last - first + 1,
        "rowsRenderedBefore": chat.bound.with(|b| b.len()),
    });

    // A: one continuous drag while the list scrolls under it.
    jump_to(chat, first, true).await;
    if let Some(start) = start_of(chat, first).await {
        let middle = rect(chat.list)
            .await
            .map_or((500.0, 300.0), |r| (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0));
        window_input::down(hwnd, start);
        frames(2).await;
        window_input::drag(hwnd, middle);
        frames(10).await;
        let began = Instant::now();
        let mut trace = Vec::new();
        let end = reveal_end(chat, hwnd, last, Some(middle), Some(&mut trace)).await;
        if let Some(end) = end {
            window_input::glide(hwnd, middle, end);
            frames(5).await;
            window_input::up(hwnd, end);
            sleep(Duration::from_millis(300)).await;
            let s = selected(chat);
            result["drag"] = json!({
                "seconds": began.elapsed().as_secs_f64(),
                "vsSourceJoinedByLf": eval::compare(&lf, &s.text),
                "vsSourceJoinedByBlankLine": eval::compare(&blank, &s.text),
                "coverage": data::coverage(&messages[first..=last], &s.text),
                "scrollSteps": trace.len(),
                "maxSelectedBytes": trace.iter().max(),
                "endpoints": endpoints(&s),
            });
        } else {
            window_input::up(hwnd, middle);
            result["drag"] = json!({ "error": "end of selection never shown" });
        }
    } else {
        result["drag"] = json!({ "error": "start not shown" });
    }
    clear(chat).await;

    // A0: a drag that stays inside one viewport, no scrolling.
    jump_to(chat, first, true).await;
    if let Some(start) = start_of(chat, first).await {
        let mut end = None;
        for ix in (first..=last.min(first + 8)).rev() {
            if let Some(point) = end_of(chat, ix).await {
                end = Some((ix, point));
                break;
            }
        }
        if let Some((end_ix, end)) = end {
            window_input::down(hwnd, start);
            frames(2).await;
            window_input::glide(hwnd, start, end);
            frames(5).await;
            window_input::up(hwnd, end);
            sleep(Duration::from_millis(300)).await;
            let s = selected(chat);
            let joined = data::expected_selection(&messages, first, end_ix);
            result["withinViewport"] = json!({
                "messages": end_ix - first + 1,
                "vsSourceJoinedByBlankLine": eval::compare(&joined, &s.text),
                "endpoints": endpoints(&s),
            });
        }
    }
    clear(chat).await;

    // B: press at the start, jump to the end without scrolling through the
    // rows between, then release there. (Shift+click cannot be faked: NSH
    // reads the modifiers from the thread's key state.)
    jump_to(chat, first, true).await;
    if let Some(start) = start_of(chat, first).await {
        window_input::down(hwnd, start);
        frames(2).await;
        window_input::drag(hwnd, (start.0 + 40.0, start.1 + 4.0));
        frames(5).await;
        jump_to(chat, last, false).await;
        if let Some(end) = end_of(chat, last).await {
            window_input::drag(hwnd, end);
            frames(5).await;
            window_input::up(hwnd, end);
            sleep(Duration::from_millis(300)).await;
            let s = selected(chat);
            result["jumpDrag"] = json!({
                "selectedBytes": s.text.len(),
                "coverage": data::coverage(&messages[first..=last], &s.text),
                "endpoints": endpoints(&s),
            });
        }
    }
    clear(chat).await;

    // E: the framework's own Select All over the transcript.
    jump_to(chat, last, false).await;
    chat.list.select_all();
    sleep(Duration::from_millis(500)).await;
    let s = selected(chat);
    result["selectAll"] = json!({
        "selectedBytes": s.text.len(),
        "coverage": data::coverage(&messages, &s.text),
    });
    clear(chat).await;

    // D: an application-owned selection. The framework names the row and
    // offset of each end (B above, after a jump); the rows between come from
    // the data.
    let ends = result["jumpDrag"]["endpoints"].clone();
    let key = |end: &str| {
        ends[end]["key"]
            .as_str()
            .and_then(|k| k.parse::<usize>().ok())
    };
    if let (Some(a), Some(f)) = (key("anchor"), key("focus")) {
        let text = data::expected_selection(&messages, a, f);
        result["appModel"] = json!({
            "endpoints": ends,
            "offsetsAreRenderedTextUtf16": true,
            "wholeMessagesVsSource": eval::compare(&blank, &text),
        });
    }
    eval::emit(args, "select", result);
}

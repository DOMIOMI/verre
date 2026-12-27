//! Scripted scenarios, driven from inside the app (no OS input).

use std::time::{Duration, Instant};

use eval_common::{self as eval, Args, Scenario, Value, data, json};
use futures::channel::oneshot;
use gpui_kit::base::TextSelection;
use gpui_kit::*;

use crate::Chat;

async fn next_frame(cx: &mut AsyncWindowContext) {
    let (tx, rx) = oneshot::channel();
    cx.on_next_frame(move |_, _| {
        let _ = tx.send(());
    });
    let _ = rx.await;
}

async fn frames(cx: &mut AsyncWindowContext, count: usize) {
    for _ in 0..count {
        next_frame(cx).await;
    }
}

async fn sleep(cx: &mut AsyncWindowContext, duration: Duration) {
    cx.background_executor().timer(duration).await;
}

fn read<R>(
    this: &WeakEntity<Chat>,
    cx: &mut AsyncWindowContext,
    f: impl FnOnce(&mut Chat, &mut Context<Chat>) -> R,
) -> Option<R> {
    this.update(cx, f).ok()
}

/// Rows currently laid out in the viewport.
fn visible(chat: &Chat) -> Vec<usize> {
    let top = chat.list.logical_scroll_top().item_ix;
    let viewport = chat.list.viewport_bounds();
    let mut out = Vec::new();
    for ix in top.saturating_sub(1)..chat.messages.len() {
        match chat.list.bounds_for_item(ix) {
            Some(b) if b.top() < viewport.bottom() => out.push(ix),
            _ if ix < top => {}
            _ => break,
        }
    }
    out
}

/// Waits until every row in view has parsed its Markdown.
async fn parsed(this: &WeakEntity<Chat>, cx: &mut AsyncWindowContext) {
    for _ in 0..2000 {
        next_frame(cx).await;
        let done = read(this, cx, |chat, cx| {
            visible(chat)
                .into_iter()
                .all(|ix| chat.cached(ix).is_some_and(|s| !s.read(cx).is_parsing()))
        })
        .unwrap_or(true);
        if done {
            break;
        }
    }
}

pub async fn run(this: WeakEntity<Chat>, cx: &mut AsyncWindowContext) {
    let Some(args) = read(&this, cx, |chat, _| chat.args()) else {
        return;
    };
    // First content: the newest row is parsed and drawn.
    let last = read(&this, cx, |chat, _| chat.messages.len() - 1).unwrap_or(0);
    loop {
        next_frame(cx).await;
        let ready = read(&this, cx, |chat, cx| {
            chat.cached(last).is_some_and(|s| !s.read(cx).is_parsing())
        })
        .unwrap_or(true);
        if ready {
            break;
        }
    }
    next_frame(cx).await;
    eval::emit(
        &args,
        "first_content",
        json!({ "ms": eval::process_age_ms() }),
    );

    match args.scenario {
        Scenario::Idle => {
            if let Some(ix) = args.at {
                jump_to(&this, cx, ix, true).await;
            }
        }
        Scenario::Big | Scenario::Scroll => {
            sleep(cx, Duration::from_secs(1)).await;
            // The single message scrolls slower so the run lasts seconds.
            let step = if args.scenario == Scenario::Big {
                40.0
            } else {
                400.0
            };
            let result = scroll_to_top(&this, cx, step).await;
            eval::emit(&args, "scroll", result);
        }
        Scenario::Stream => {
            sleep(cx, Duration::from_secs(1)).await;
            stream(&this, cx, &args).await;
        }
        Scenario::Select => {
            sleep(cx, Duration::from_millis(500)).await;
            select(&this, cx, &args).await;
        }
    }
    eval::emit(&args, "settled", json!({ "ms": eval::process_age_ms() }));
    // Scripted runs exit; a launch without flags stays open.
    if args.hold > 0 || args.scenario != Scenario::Idle {
        sleep(cx, Duration::from_secs(args.hold)).await;
        let _ = cx.update(|_, cx| cx.quit());
    }
}

fn intervals(starts: &[Instant]) -> Vec<f64> {
    starts
        .windows(2)
        .map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0)
        .collect()
}

fn start_recording(this: &WeakEntity<Chat>, cx: &mut AsyncWindowContext) {
    read(this, cx, |chat, _| {
        chat.frame_starts.clear();
        chat.frame_cpu.borrow_mut().clear();
        chat.recording = true;
    });
}

fn stop_recording(this: &WeakEntity<Chat>, cx: &mut AsyncWindowContext) -> Value {
    read(this, cx, |chat, _| {
        chat.recording = false;
        json!({
            "frameCpuMs": eval::summary(&chat.frame_cpu.borrow()),
            "frameIntervalMs": eval::summary(&intervals(&chat.frame_starts)),
            // Frames that missed 60 Hz: how many, and the first ten as
            // [index, main-thread ms].
            "framesOver16ms": chat.frame_cpu.borrow().iter().filter(|ms| **ms > 16.7).count(),
            "slowFrames": chat.frame_cpu.borrow().iter().enumerate()
                .filter(|(_, ms)| **ms > 16.7)
                .take(10)
                .map(|(i, ms)| json!([i, ms.round()]))
                .collect::<Vec<_>>(),
        })
    })
    .unwrap_or_default()
}

fn viewport(this: &WeakEntity<Chat>, cx: &mut AsyncWindowContext) -> Value {
    let size = read(this, cx, |chat, _| chat.list.viewport_bounds().size);
    size.map_or(Value::Null, |s| {
        json!([f32::from(s.width), f32::from(s.height)])
    })
}

async fn scroll_to_top(this: &WeakEntity<Chat>, cx: &mut AsyncWindowContext, step: f32) -> Value {
    start_recording(this, cx);
    let cpu = eval::process_cpu_ms();
    let started = Instant::now();
    let mut steps = 0u32;
    // A wheel notch of 400 px per frame, the path a reader's scroll takes.
    let centre = read(this, cx, |chat, _| chat.list.viewport_bounds().center()).unwrap_or_default();
    let mut stalled = 0u32;
    let mut previous = None;
    loop {
        let top = read(this, cx, |chat, _| chat.list.logical_scroll_top());
        let Some(top) = top else { break };
        if top.item_ix == 0 && top.offset_in_item <= px(0.5) {
            break;
        }
        stalled = if previous == Some((top.item_ix, top.offset_in_item)) {
            stalled + 1
        } else {
            0
        };
        previous = Some((top.item_ix, top.offset_in_item));
        wheel(cx, centre, px(-step));
        next_frame(cx).await;
        steps += 1;
        if steps > 200_000 || stalled > 500 {
            break;
        }
    }
    let seconds = started.elapsed().as_secs_f64();
    let cpu = eval::process_cpu_ms() - cpu;
    let mut result = stop_recording(this, cx);
    result["processCpuMs"] = json!(cpu);
    result["viewport"] = viewport(this, cx);
    result["steps"] = json!(steps);
    result["seconds"] = json!(seconds);
    result["stepPx"] = json!(step);
    result["rowsRendered"] = json!(read(this, cx, |c, _| c.rendered_rows.len()).unwrap_or(0));
    result["rows"] = json!(read(this, cx, |c, _| c.messages.len()).unwrap_or(0));
    result["endPosition"] = json!(read(this, cx, |c, _| {
        let top = c.list.logical_scroll_top();
        (top.item_ix, f32::from(top.offset_in_item))
    }));
    result
}

/// Distance between the newest row's painted bottom and the viewport's bottom.
fn tail_gap(chat: &Chat) -> Option<f32> {
    let row = chat.tail.get()?;
    Some(f32::from(row.bottom() - chat.list.viewport_bounds().bottom()).abs())
}

/// The top item, the offset into it and where the newest row was painted.
fn place(chat: &Chat) -> (usize, f32, Option<f32>) {
    let top = chat.list.logical_scroll_top();
    let tail = chat.tail.get().map(|b| f32::from(b.origin.y));
    (top.item_ix, f32::from(top.offset_in_item), tail)
}

async fn stream(this: &WeakEntity<Chat>, cx: &mut AsyncWindowContext, args: &Args) {
    let chunks = data::stream_chunks(1000);
    let tick = Duration::from_millis(25);
    start_recording(this, cx);
    let cpu = eval::process_cpu_ms();
    let began = Instant::now();
    let mut max_gap = 0f32;
    let mut gap_over_1px = 0u32;
    let mut unfollowed = 0u32;
    let mut samples = 0u32;
    for (i, chunk) in chunks[..800].iter().enumerate() {
        let due = tick * i as u32;
        if let Some(wait) = due.checked_sub(began.elapsed()) {
            sleep(cx, wait).await;
        }
        read(this, cx, |chat, cx| {
            // The previous chunk's layout, before this one is applied.
            if let Some(gap) = tail_gap(chat) {
                max_gap = max_gap.max(gap);
                gap_over_1px += u32::from(gap > 1.0);
                samples += 1;
            }
            unfollowed += u32::from(!chat.list.is_following_tail());
            chat.append(chunk, cx);
        });
    }
    frames(cx, 10).await;
    let final_gap = read(this, cx, |chat, _| tail_gap(chat)).flatten();
    let seconds = began.elapsed().as_secs_f64();
    let cpu = eval::process_cpu_ms() - cpu;
    let mut result = stop_recording(this, cx);
    result["processCpuMs"] = json!(cpu);
    result["viewport"] = viewport(this, cx);
    result["seconds"] = json!(seconds);
    result["chunks"] = json!(800);
    result["pinned"] = json!({
        "maxGapPx": max_gap,
        "samplesOver1px": gap_over_1px,
        "samplesNotFollowing": unfollowed,
        "samples": samples,
        "finalGapPx": final_gap,
    });

    // Scrolled up: the view must stay where the reader put it.
    let centre = read(this, cx, |chat, _| chat.list.viewport_bounds().center()).unwrap_or_default();
    wheel(cx, centre, px(-1500.));
    frames(cx, 30).await;
    let anchor = read(this, cx, |chat, _| place(chat));
    let began = Instant::now();
    for (i, chunk) in chunks[800..].iter().enumerate() {
        let due = tick * i as u32;
        if let Some(wait) = due.checked_sub(began.elapsed()) {
            sleep(cx, wait).await;
        }
        read(this, cx, |chat, cx| chat.append(chunk, cx));
    }
    frames(cx, 30).await;
    let after = read(this, cx, |chat, _| place(chat));
    if let (Some(a), Some(b)) = (anchor, after) {
        result["scrolledUp"] = json!({
            "chunks": 200,
            "before": { "item": a.0, "offset": a.1, "tailTop": a.2 },
            "after": { "item": b.0, "offset": b.1, "tailTop": b.2 },
            "moved": a.0 != b.0 || (a.1 - b.1).abs() > 0.5 || a.2.zip(b.2).is_none_or(|(x, y)| (x - y).abs() > 0.5),
        });
    }
    eval::emit(args, "stream", result);
}

/// Where the caret at `offset` of row `ix` was painted.
fn caret(
    this: &WeakEntity<Chat>,
    cx: &mut AsyncWindowContext,
    ix: usize,
    offset: usize,
) -> Option<Point<Pixels>> {
    read(this, cx, |chat, cx| {
        let affinity = if offset == 0 {
            gpui_kit::component::text::CaretAffinity::Downstream
        } else {
            gpui_kit::component::text::CaretAffinity::Upstream
        };
        let bounds = chat
            .cached(ix)?
            .read(cx)
            .bounds_for_source_offset(offset, affinity)?;
        let viewport = chat.list.viewport_bounds();
        let y = bounds.center().y;
        (y > viewport.top() && y < viewport.bottom()).then(|| {
            let dx = if offset == 0 { px(1.) } else { px(3.) };
            point(bounds.left() + dx, y)
        })
    })
    .flatten()
}

fn mouse(cx: &mut AsyncWindowContext, event: PlatformInput) {
    let _ = cx.update(|window, cx| {
        window.dispatch_event(event, cx);
    });
}

fn down(cx: &mut AsyncWindowContext, position: Point<Pixels>, shift: bool) {
    // A real pointer is over the spot before it presses.
    mouse(
        cx,
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::default(),
        }),
    );
    mouse(
        cx,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers {
                shift,
                ..Default::default()
            },
            click_count: 1,
            first_mouse: false,
        }),
    );
}

fn drag(cx: &mut AsyncWindowContext, position: Point<Pixels>) {
    mouse(
        cx,
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }),
    );
}

/// A drag in steps, as a moving mouse reports it.
async fn glide(cx: &mut AsyncWindowContext, from: Point<Pixels>, to: Point<Pixels>) {
    for i in 1..=12 {
        let t = i as f32 / 12.0;
        drag(
            cx,
            point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t),
        );
        next_frame(cx).await;
    }
}

fn up(cx: &mut AsyncWindowContext, position: Point<Pixels>) {
    mouse(
        cx,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
    );
}

/// A wheel notch over the list, as a user scrolling while dragging.
fn wheel(cx: &mut AsyncWindowContext, position: Point<Pixels>, down_by: Pixels) {
    mouse(
        cx,
        PlatformInput::Scroll(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), -down_by)),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        }),
    );
}

fn selected(cx: &mut AsyncWindowContext) -> String {
    cx.update(|window, cx| TextSelection::selected_text(window, cx))
        .unwrap_or_default()
}

fn clear(cx: &mut AsyncWindowContext) {
    let _ = cx.update(|window, cx| TextSelection::clear(window, cx));
}

async fn jump_to(this: &WeakEntity<Chat>, cx: &mut AsyncWindowContext, ix: usize, at_top: bool) {
    read(this, cx, |chat, cx| {
        if at_top {
            chat.list.scroll_to(ListOffset {
                item_ix: ix,
                offset_in_item: px(0.),
            });
        } else {
            chat.list.scroll_to_reveal_item(ix);
        }
        cx.notify();
    });
    parsed(this, cx).await;
    frames(cx, 3).await;
}

/// Scrolls until the end of row `ix` shows, returning where it is.
async fn reveal_end(
    this: &WeakEntity<Chat>,
    cx: &mut AsyncWindowContext,
    ix: usize,
    len: usize,
    drag_at: Option<Point<Pixels>>,
    mut trace: Option<&mut Vec<usize>>,
) -> Option<Point<Pixels>> {
    for _ in 0..5000 {
        if let Some(point) = caret(this, cx, ix, len) {
            return Some(point);
        }
        let viewport = read(this, cx, |chat, _| chat.list.viewport_bounds())?;
        wheel(
            cx,
            drag_at.unwrap_or(viewport.center()),
            viewport.size.height * 0.4,
        );
        parsed(this, cx).await;
        if let Some(at) = drag_at {
            drag(cx, at);
            next_frame(cx).await;
            if let Some(trace) = trace.as_deref_mut() {
                trace.push(selected(cx).len());
            }
        }
    }
    None
}

async fn select(this: &WeakEntity<Chat>, cx: &mut AsyncWindowContext, args: &Args) {
    let (first, last) = args.range;
    let Some((messages, rows_before)) = read(this, cx, |chat, _| {
        (chat.messages.clone(), chat.rendered_rows.len())
    }) else {
        return;
    };
    let lf = messages[first..=last]
        .iter()
        .map(|m| m.markdown.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let blank = data::expected_selection(&messages, first, last);
    let len = messages[last].markdown.len();

    // A: one continuous drag while the list scrolls under it.
    jump_to(this, cx, first, true).await;
    let start = caret(this, cx, first, 0);
    let mut result = json!({ "first": first, "last": last, "messages": last - first + 1, "rowsRenderedBefore": rows_before });
    if let Some(start) = start {
        let middle =
            read(this, cx, |chat, _| chat.list.viewport_bounds().center()).unwrap_or(start);
        down(cx, start, false);
        frames(cx, 2).await;
        drag(cx, middle);
        frames(cx, 2).await;
        let began = Instant::now();
        let mut trace = Vec::new();
        let end = reveal_end(this, cx, last, len, Some(middle), Some(&mut trace)).await;
        if let Some(end) = end {
            glide(cx, middle, end).await;
            frames(cx, 2).await;
            up(cx, end);
            frames(cx, 3).await;
            let text = selected(cx);
            result["drag"] = json!({
                "seconds": began.elapsed().as_secs_f64(),
                "vsSourceJoinedByLf": eval::compare(&lf, &text),
                "vsSourceJoinedByBlankLine": eval::compare(&blank, &text),
                "coverage": data::coverage(&messages[first..=last], &text),
                "scrollSteps": trace.len(),
                "maxSelectedBytes": trace.iter().max(),
                "firstEmptyAtStep": trace.iter().position(|&n| n == 0),
            });
        } else {
            up(cx, middle);
            result["drag"] = json!({ "error": "end of selection never painted" });
        }
    } else {
        result["drag"] = json!({ "error": "start caret not painted" });
    }
    clear(cx);
    frames(cx, 3).await;

    // A0: a drag that stays inside one viewport, no scrolling.
    jump_to(this, cx, first, true).await;
    if let Some(start) = caret(this, cx, first, 0) {
        let end = (first..=last)
            .rev()
            .find_map(|ix| caret(this, cx, ix, messages[ix].markdown.len()).map(|p| (ix, p)));
        if let Some((end_ix, end)) = end {
            down(cx, start, false);
            frames(cx, 2).await;
            glide(cx, start, end).await;
            frames(cx, 2).await;
            up(cx, end);
            frames(cx, 3).await;
            let joined = messages[first..=end_ix]
                .iter()
                .map(|m| m.markdown.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            result["withinViewport"] = json!({
                "messages": end_ix - first + 1,
                "vsSourceJoinedByLf": eval::compare(&joined, &selected(cx)),
            });
        }
        clear(cx);
        frames(cx, 3).await;
    }

    // B and C: press at the start, jump to the end without painting the rows
    // between, then extend. Drop the parsed rows so nothing is left over.
    for shift in [false, true] {
        jump_to(this, cx, first, true).await;
        let Some(start) = caret(this, cx, first, 0) else {
            continue;
        };
        down(cx, start, false);
        if shift {
            up(cx, start);
        } else {
            drag(cx, start + point(px(40.), px(4.)));
        }
        frames(cx, 3).await;
        jump_to(this, cx, last, false).await;
        let end = reveal_end(this, cx, last, len, None, None).await;
        let key = if shift { "jumpShiftClick" } else { "jumpDrag" };
        let Some(end) = end else {
            result[key] = json!({ "error": "end caret not painted" });
            continue;
        };
        if shift {
            down(cx, end, true);
        } else {
            glide(cx, start + point(px(40.), px(4.)), end).await;
        }
        frames(cx, 2).await;
        up(cx, end);
        frames(cx, 3).await;
        let text = selected(cx);
        result[key] = json!({
            "selectedBytes": text.len(),
            "coverage": data::coverage(&messages[first..=last], &text),
        });
        clear(cx);
        frames(cx, 3).await;
    }

    // D: an application-owned selection: hit-test both ends with the
    // framework, take the rows between from the data, render nothing between.
    let rows_rendered = read(this, cx, |chat, _| chat.rendered_rows.len()).unwrap_or(0);
    jump_to(this, cx, first, true).await;
    let anchor = hit(this, cx, first, 0);
    jump_to(this, cx, last, false).await;
    reveal_end(this, cx, last, len, None, None).await;
    let focus = hit(this, cx, last, len);
    let parsed_rows = read(this, cx, |chat, _| chat.rendered_rows.len()).unwrap_or(0);
    if let (Some(anchor), Some(focus)) = (anchor, focus) {
        let text = if first == last {
            messages[first].markdown[anchor..focus].to_string()
        } else {
            let mut text = messages[first].markdown[anchor..].to_string();
            for message in &messages[first + 1..last] {
                text.push_str("\n\n");
                text.push_str(&message.markdown);
            }
            text.push_str("\n\n");
            text.push_str(&messages[last].markdown[..focus]);
            text
        };
        result["appModel"] = json!({
            "anchorOffset": anchor,
            "focusOffset": focus,
            "focusLen": len,
            "newRowsRendered": parsed_rows.saturating_sub(rows_rendered),
            "vsSource": eval::compare(&blank, &text),
        });
    }
    eval::emit(args, "select", result);
}

/// The source offset the framework reports under the caret of `offset`.
fn hit(
    this: &WeakEntity<Chat>,
    cx: &mut AsyncWindowContext,
    ix: usize,
    offset: usize,
) -> Option<usize> {
    let point = caret(this, cx, ix, offset)?;
    read(this, cx, |chat, cx| {
        chat.cached(ix)?
            .read(cx)
            .source_offset_for_point(point)
            .map(|hit| hit.offset())
    })
    .flatten()
}

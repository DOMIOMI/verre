//! Text selection across the conversation, owned by the app because the list draws only the
//! rows in view. Positions, order and copied text live in `verre_client::selection`; this reads
//! the pointer, paints the selected text and writes the clipboard.

use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc, time::Duration};

use gpui_kit::base::text::CaretAffinity;
use gpui_kit::base::{ElementExt as _, TextSelection};
use gpui_kit::component::text::TextViewState;
use gpui_kit::*;
use verre_client::{
    markdown::Files,
    selection::{
        Block, Copied, Document, Key, Kind, Place, Point as Caret, Reader, Selection, Span, Unit,
        paragraph_at, word_at,
    },
    timeline::Segment,
};
use verre_proto::Item;

use super::timeline::TimelineView;
use crate::{desktop, theme};

/// How close to the top or bottom edge a drag starts scrolling.
const EDGE: f32 = 20.;
/// Pointer travel that turns a press into a drag.
const SLOP: f32 = 3.;
/// The scrollbar's strip, where a press selects nothing.
const SCROLLBAR: f32 = 14.;

#[derive(Clone)]
enum RunText {
    Markdown(Entity<TextViewState>),
    Plain(TextLayout),
}

/// One painted stretch of selectable text.
struct Run {
    key: Key,
    /// Where it starts in its block, and how long it is.
    base: usize,
    len: usize,
    /// The part of it that is not clipped away.
    bounds: Bounds<Pixels>,
    text: RunText,
}

type Runs = Rc<RefCell<Vec<Run>>>;

/// What the texts of the row being rendered need to register and paint themselves.
#[derive(Clone, Default)]
pub struct Paint {
    runs: Runs,
    span: Option<Span>,
    row: usize,
    /// The row's texts in reading order, needed only where the selection starts or ends in it.
    order: Rc<Vec<Key>>,
    /// The tool call whose steps are being drawn.
    pub nest: Option<String>,
    color: Hsla,
}

impl Paint {
    fn key(&self, item: &str, part: &str) -> Key {
        Key {
            top: self.nest.as_deref().unwrap_or(item).to_owned(),
            item: item.to_owned(),
            part: part.to_owned(),
        }
    }

    /// The selected bytes of a block of `len` bytes.
    pub fn range(&self, item: &str, part: &str, len: usize) -> Option<Range<usize>> {
        let span = self.span.as_ref()?;
        if span.covers(self.row) {
            return (len > 0).then_some(0..len);
        }
        let key = self.key(item, part);
        let block = self.order.iter().position(|other| *other == key)?;
        span.range(self.row, block, len)
    }

    pub fn background(&self) -> Hsla {
        self.color
    }

    fn record(&self, key: Key, base: usize, len: usize, text: RunText) -> Div {
        let runs = self.runs.clone();
        div()
            .relative()
            .cursor_text()
            .on_prepaint(move |bounds, window, _| {
                runs.borrow_mut().push(Run {
                    key,
                    base,
                    len,
                    bounds: bounds.intersect(&window.content_mask().bounds),
                    text,
                });
            })
    }

    /// Markdown drawn by `view`, whose selection is painted as a highlight of `state`.
    pub fn markdown(
        &self,
        item: &str,
        part: &str,
        state: &Entity<TextViewState>,
        view: impl IntoElement,
    ) -> Div {
        let text = RunText::Markdown(state.clone());
        self.record(self.key(item, part), 0, 0, text).child(view)
    }
}

/// Where one block's plain text goes; `None` leaves it unselectable.
#[derive(Clone)]
pub struct Slot<'a> {
    pub paint: &'a Paint,
    pub item: &'a str,
    pub part: String,
}

impl Slot<'_> {
    /// Text drawn at byte `base` of a block of `total` bytes, `len` of them its own. A line may
    /// be drawn as a space while holding nothing.
    pub fn run(
        &self,
        base: usize,
        len: usize,
        total: usize,
        text: SharedString,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
    ) -> (Div, TextLayout) {
        let selected = self
            .paint
            .range(self.item, &self.part, total)
            .and_then(|range| {
                let start = range.start.max(base) - base;
                let end = range.end.min(base + len).checked_sub(base)?;
                (start < end).then_some(start..end)
            })
            .map(|range| {
                let style = HighlightStyle {
                    background_color: Some(self.paint.background()),
                    ..Default::default()
                };
                (range, style)
            });
        let styled = StyledText::new(text)
            .with_highlights(combine_highlights(highlights, selected).collect::<Vec<_>>());
        let layout = styled.layout().clone();
        let key = self.paint.key(self.item, &self.part);
        let run = self
            .paint
            .record(key, base, len, RunText::Plain(layout.clone()));
        (run.child(styled), layout)
    }

    /// A whole block in one run.
    pub fn text(&self, text: String, highlights: Vec<(Range<usize>, HighlightStyle)>) -> Div {
        let len = text.len();
        self.run(0, len, len, text.into(), highlights).0
    }
}

struct Drag {
    origin: Point<Pixels>,
    pointer: Point<Pixels>,
    moved: bool,
    _tick: Task<()>,
}

#[derive(Default)]
pub struct Selecting {
    selection: Option<Selection>,
    /// The selection in reading order, as of this frame.
    span: Option<Span>,
    /// The row of each timeline item.
    pub rows: HashMap<String, usize>,
    runs: Runs,
    drag: Option<Drag>,
    pub paint: Paint,
}

impl Selecting {
    pub fn index(items: &[Item], segments: &[Segment]) -> HashMap<String, usize> {
        let mut rows = HashMap::with_capacity(items.len());
        for (row, segment) in segments.iter().enumerate() {
            let at = match segment {
                Segment::Item(at) => std::slice::from_ref(at),
                Segment::Group { items: group, .. } => group,
            };
            for item in at.iter().filter_map(|&at| items.get(at)) {
                rows.insert(item.id.clone(), row);
            }
        }
        rows
    }
}

/// The conversation as it would be drawn, for ordering and copying.
struct Page<'a> {
    view: &'a TimelineView,
    items: &'a [Item],
    files: Files,
}

impl Document for Page<'_> {
    fn rows(&self) -> usize {
        self.view.timeline.segments.len()
    }

    fn row_of(&self, top: &str) -> Option<usize> {
        self.view.selecting.rows.get(top).copied()
    }

    fn blocks(&self, row: usize, text: bool) -> Vec<Block> {
        let expanded = |id: &str| self.view.expanded.contains(id);
        let mut reader = Reader {
            expanded: &expanded,
            files: self.files,
            text,
            out: Vec::new(),
        };
        if let Some(segment) = self.view.timeline.segments.get(row) {
            reader.segment(self.items, segment);
        }
        reader.out
    }
}

/// Puts a selection on the clipboard as plain text, with its HTML where the system takes both.
pub fn write(copied: &Copied, window: &Window, cx: &mut App) {
    let text = copied.text.replace("\r\n", "\n");
    if !desktop::clipboard::write_html(window, &copied.html, &text) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

/// The boundary of `text` nearest `at`.
fn nearest(layout: &TextLayout, at: Point<Pixels>) -> usize {
    let index = layout.index_for_position(at).unwrap_or_else(|index| index);
    let text = layout.text();
    let next = text
        .get(index..)
        .and_then(|rest| rest.chars().next())
        .map(|ch| index + ch.len_utf8());
    if let Some(next) = next
        && let Some(a) = layout.position_for_index(index)
        && let Some(b) = layout.position_for_index(next)
        && a.y == b.y
        && at.x > (a.x + b.x) / 2.
    {
        return next;
    }
    index
}

impl TimelineView {
    fn page<'a>(&'a self, cx: &'a App) -> Option<Page<'a>> {
        let (items, _) = self.thread(self.model.read(cx))?.timeline();
        let files = if self.cwd(cx).is_some() {
            Files::Folder
        } else {
            Files::Absolute
        };
        Some(Page {
            view: self,
            items,
            files,
        })
    }

    /// Places the selection among the rows of this frame.
    pub(super) fn place_selection(&mut self, cx: &App) {
        let span = match (&self.selecting.selection, self.page(cx)) {
            (Some(selection), Some(page)) => selection.span(&page),
            _ => None,
        };
        if span.is_none() && self.selecting.drag.is_none() {
            self.selecting.selection = None;
        }
        self.selecting.span = span.filter(|span| !span.is_empty());
    }

    /// Forgets the texts of the last frame before this one draws its own.
    pub(super) fn forget_runs(&mut self) {
        self.selecting.runs.borrow_mut().clear();
    }

    pub(super) fn paint_row(&mut self, row: usize, cx: &App) {
        let span = self.selecting.span;
        let ends = span.is_some_and(|span| span.start.row == row || span.end.row == row);
        let order = match self.page(cx).filter(|_| ends) {
            Some(page) => page.blocks(row, false).into_iter().map(|b| b.key).collect(),
            None => Vec::new(),
        };
        self.selecting.paint = Paint {
            runs: self.selecting.runs.clone(),
            span,
            row,
            order: Rc::new(order),
            nest: None,
            color: theme::color(cx, "primary").opacity(0.28),
        };
    }

    /// The blocks' ends at `position`: a caret, or the word or paragraph around it.
    fn hit(&self, position: Point<Pixels>, unit: Unit, cx: &App) -> Option<(Caret, Caret)> {
        let viewport = self.list.viewport_bounds();
        let at = point(
            position.x,
            position
                .y
                .max(viewport.top() + px(1.))
                .min(viewport.bottom() - px(1.)),
        );
        let runs = self.selecting.runs.borrow();
        let run = runs
            .iter()
            .filter(|run| run.bounds.size.height > px(0.) && run.bounds.size.width >= px(0.))
            .min_by(|a, b| {
                let away = |bounds: &Bounds<Pixels>| {
                    let y = (bounds.top() - at.y)
                        .max(at.y - bounds.bottom())
                        .max(px(0.));
                    let x = (bounds.left() - at.x)
                        .max(at.x - bounds.right())
                        .max(px(0.));
                    (y, x)
                };
                away(&a.bounds)
                    .partial_cmp(&away(&b.bounds))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })?;
        // Borrowed where possible: this runs on every pointer move of a drag.
        let rendered = match &run.text {
            RunText::Markdown(state) => Some(state.read(cx).rendered_text()),
            RunText::Plain(_) => None,
        };
        let len = rendered
            .as_ref()
            .map_or(run.len, |text| text.source().len());
        let bounds = run.bounds;
        let offset = if at.y < bounds.top() {
            0
        } else if at.y >= bounds.bottom() {
            len
        } else {
            let inside = point(at.x.max(bounds.left()).min(bounds.right() - px(0.5)), at.y);
            match &run.text {
                RunText::Markdown(state) => state
                    .read(cx)
                    .source_offset_for_point(inside)
                    .map(|hit| hit.offset())
                    .unwrap_or(if inside.x > bounds.center().x { len } else { 0 }),
                RunText::Plain(layout) => nearest(layout, inside),
            }
        }
        .min(len);
        let range = match (unit, &rendered, &run.text) {
            (Unit::Char, ..) => offset..offset,
            (Unit::Word, Some(text), _) => word_at(text.source(), offset),
            (Unit::Word, None, RunText::Plain(layout)) => word_at(&layout.text(), offset),
            (Unit::Paragraph, Some(text), _) => paragraph_at(Kind::Markdown, text.source(), offset),
            (Unit::Paragraph, None, RunText::Plain(layout)) => {
                paragraph_at(Kind::Plain, &layout.text(), offset)
            }
            (_, None, RunText::Markdown(_)) => offset..offset,
        };
        let caret = |offset: usize| Caret {
            key: run.key.clone(),
            offset: run.base + offset.min(len),
        };
        Some((caret(range.start), caret(range.end)))
    }

    /// Whether the press went to a Markdown view, which focuses itself and so claims it.
    fn focused_text(&self, position: Point<Pixels>, window: &Window, cx: &App) -> bool {
        self.selecting.runs.borrow().iter().any(|run| {
            run.bounds.contains(&position)
                && matches!(&run.text, RunText::Markdown(state)
                    if state.read(cx).focus_handle().is_focused(window))
        })
    }

    pub(super) fn select_press(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let viewport = self.list.viewport_bounds();
        // A control keeps its press; text that took the focus for itself does not.
        if (window.default_prevented() && !self.focused_text(event.position, window, cx))
            || !viewport.contains(&event.position)
            || event.position.x > viewport.right() - px(SCROLLBAR * self.scroll.zoom)
        {
            return;
        }
        let extending = event.modifiers.shift && self.selecting.selection.is_some();
        let unit = match (&self.selecting.selection, event.click_count) {
            (Some(selection), _) if extending => selection.unit,
            (_, 0 | 1) => Unit::Char,
            (_, 2) => Unit::Word,
            _ => Unit::Paragraph,
        };
        let Some((from, to)) = self.hit(event.position, unit, cx) else {
            return;
        };
        window.focus(&self.scroll.focus, cx);
        window.prevent_default();
        TextSelection::clear(window, cx);
        match &mut self.selecting.selection {
            Some(selection) if extending => selection.extend(from, to),
            _ => self.selecting.selection = Some(Selection::new(from, to, unit)),
        }
        let tick = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if this.update(cx, |this, cx| this.select_tick(cx)).is_err() {
                    break;
                }
            }
        });
        self.selecting.drag = Some(Drag {
            origin: event.position,
            pointer: event.position,
            moved: extending || unit != Unit::Char,
            _tick: tick,
        });
        cx.notify();
    }

    fn select_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let slop = px(SLOP);
        let Some(drag) = &mut self.selecting.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.select_release(cx);
            return;
        }
        drag.pointer = event.position;
        let travel = event.position - drag.origin;
        drag.moved |= travel.x.abs() > slop || travel.y.abs() > slop;
        if drag.moved {
            self.drag_to(cx);
        }
    }

    fn drag_to(&mut self, cx: &mut Context<Self>) {
        let (Some(drag), Some(selection)) = (&self.selecting.drag, &self.selecting.selection)
        else {
            return;
        };
        let Some((from, to)) = self.hit(drag.pointer, selection.unit, cx) else {
            return;
        };
        let mut next = selection.clone();
        next.extend(from, to);
        if next != *selection {
            self.selecting.selection = Some(next);
            cx.notify();
        }
    }

    /// Scrolls while the drag is at or beyond an edge, and follows what moves under the pointer.
    fn select_tick(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.selecting.drag.as_ref().filter(|drag| drag.moved) else {
            return;
        };
        let viewport = self.list.viewport_bounds();
        let edge = px(EDGE * self.scroll.zoom);
        let y = drag.pointer.y;
        let beyond = if y < viewport.top() + edge {
            y - viewport.top() - edge
        } else if y > viewport.bottom() - edge {
            y - viewport.bottom() + edge
        } else {
            px(0.)
        };
        if beyond != px(0.) {
            let most = viewport.size.height / 4.;
            self.nudge((beyond * 0.4).max(-most).min(most), cx);
        }
        self.drag_to(cx);
    }

    /// Ends the drag; true when it selected something, so the release is not also a click.
    fn select_release(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(drag) = self.selecting.drag.take() else {
            return false;
        };
        cx.notify();
        drag.moved && self.selected(cx).is_some()
    }

    /// Watches the pointer outside the timeline too while a drag is on.
    pub(super) fn drag_watch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let moved = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase.bubble() {
                        let _ = moved.update(cx, |this, cx| this.select_move(event, cx));
                    }
                });
                // Painted after the rows, so it runs before their links see the release.
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase.bubble()
                        && event.button == MouseButton::Left
                        && view
                            .update(cx, |this, cx| this.select_release(cx))
                            .unwrap_or(false)
                    {
                        window.prevent_default();
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// The selected text as a copy would take it.
    pub(super) fn selected(&self, cx: &App) -> Option<Copied> {
        let page = self.page(cx)?;
        let span = self.selecting.selection.as_ref()?.span(&page)?;
        if span.is_empty() {
            return None;
        }
        Some(verre_client::selection::copy(&page, &span))
            .filter(|copied| !copied.text.trim().is_empty())
    }

    pub(super) fn copy_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(copied) = self.selected(cx) else {
            return false;
        };
        write(&copied, window, cx);
        true
    }

    /// Selects every loaded message.
    pub(super) fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        TextSelection::clear(window, cx);
        self.selecting.selection = self.page(cx).and_then(|page| Selection::all(&page));
        cx.notify();
    }

    /// Whether there was selected text to clear.
    pub(super) fn clear_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.selecting.span.take().is_some();
        self.selecting.drag = None;
        if self.selecting.selection.take().is_some() || had {
            cx.notify();
        }
        self.hide_quote_bar(cx) || had
    }

    /// The boxes of the carets where the selection starts and ends, when they are in view.
    pub(super) fn selection_ends(
        &self,
        cx: &App,
    ) -> (Option<Bounds<Pixels>>, Option<Bounds<Pixels>>) {
        let (Some(span), Some(page)) = (self.selecting.span, self.page(cx)) else {
            return (None, None);
        };
        let runs = self.selecting.runs.borrow();
        let caret = |place: Place, affinity: CaretAffinity| {
            let key = page
                .blocks(place.row, false)
                .into_iter()
                .nth(place.block)?
                .key;
            let mut held = runs.iter().filter(|run| {
                run.key == key
                    && (matches!(run.text, RunText::Markdown(_))
                        || (run.base..=run.base + run.len).contains(&place.offset))
            });
            let run = held.next()?;
            match &run.text {
                RunText::Markdown(state) => state
                    .read(cx)
                    .bounds_for_source_offset(place.offset, affinity),
                RunText::Plain(layout) => layout
                    .position_for_index(place.offset - run.base)
                    .map(|at| Bounds::new(at, size(px(0.), layout.line_height()))),
            }
        };
        (
            caret(span.start, CaretAffinity::Downstream),
            caret(span.end, CaretAffinity::Upstream),
        )
    }
}

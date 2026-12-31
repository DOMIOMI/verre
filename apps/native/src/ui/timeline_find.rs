//! Find in the conversation: the bar, marking matches in the rendered text, and bringing a
//! match into view anywhere in a long, virtualised thread.

use std::{cell::Cell, rc::Rc};

use gpui_kit::base::text::{CaretAffinity, RangeHighlight, RenderedText};
use gpui_kit::component::text::TextViewState;
use gpui_kit::*;
use verre_client::find::{self, Occurrence};
use verre_proto::ItemKind;

use super::find::{FindBar, FindEvent};
use super::timeline::TimelineView;
use super::timeline_jump::Tucked;
use crate::theme;

/// Frames to wait for a row to be drawn before settling for what is there.
const FRAMES: u8 = 30;
/// The room an open find bar takes above the first line, in design pixels.
pub(super) const FIND_ROOM: f32 = 40.;

/// What the open bar asks the timeline to mark.
/// What one view's highlights were made from.
#[derive(PartialEq)]
struct Painted {
    text: RenderedText,
    query: Option<String>,
    active: Option<usize>,
    selected: Option<std::ops::Range<usize>>,
}

#[derive(Default)]
pub struct Matches {
    pub bar: Option<(Entity<FindBar>, Subscription)>,
    /// The match being shown.
    pub active: Option<Occurrence>,
    /// The text each message was last marked for.
    painted: std::collections::HashMap<String, Painted>,
    /// Where the active match of a plain-text message was drawn.
    pub line: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Bumped for each match shown, so its line is reported again.
    pub shown: u64,
}

/// A match on its way into view.
pub struct Settle {
    seq: u64,
    row: usize,
    frames: u8,
    revealed: bool,
}

impl TimelineView {
    /// The query being marked in this conversation.
    pub(super) fn find_query(&self, cx: &App) -> Option<String> {
        self.matches.bar.as_ref()?;
        self.model
            .read(cx)
            .store
            .find
            .as_ref()
            .filter(|find| find.thread_id == self.thread_id && !find.query.trim().is_empty())
            .map(|find| find.query.clone())
    }

    /// Creates or removes the bar as the store opens or closes it.
    pub(super) fn sync_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.primary
            && self
                .model
                .read(cx)
                .store
                .find
                .as_ref()
                .is_some_and(|find| find.thread_id == self.thread_id);
        match (open, self.matches.bar.is_some()) {
            (true, false) => {
                let view = cx.weak_entity();
                let reading = move |cx: &App| {
                    view.read_with(cx, |this, cx| this.reading_ordinal(cx))
                        .unwrap_or(u64::MAX)
                };
                let (model, thread) = (self.model.clone(), self.thread_id.clone());
                let bar = cx.new(|cx| FindBar::new(model, thread, reading, window, cx));
                let events = cx.subscribe_in(&bar, window, |this, _, event, window, cx| {
                    let FindEvent::Reveal(occurrence) = event;
                    this.reveal_match(occurrence.clone(), window, cx);
                });
                self.matches.bar = Some((bar, events));
                self.make_find_room(true);
                cx.notify();
            }
            (false, true) => {
                self.matches.bar = None;
                self.matches.active = None;
                self.cancel_jump();
                self.clear_marks(cx);
                self.make_find_room(false);
                cx.notify();
            }
            (true, true) => cx.notify(),
            (false, false) => {}
        }
    }

    /// The first row grows or shrinks by the bar's room without moving what is being read.
    fn make_find_room(&mut self, open: bool) {
        if self.rows() == 0 {
            return;
        }
        let top = self.list.logical_scroll_top();
        self.list.remeasure_items(0..1);
        if !self.list.is_following_tail() && top.item_ix == 0 && top.offset_in_item > px(0.) {
            let room = px(FIND_ROOM * self.scroll.zoom);
            let offset = if open {
                top.offset_in_item + room
            } else {
                (top.offset_in_item - room).max(px(0.))
            };
            self.list.scroll_to(ListOffset {
                item_ix: 0,
                offset_in_item: offset,
            });
        }
    }

    fn clear_marks(&mut self, cx: &mut Context<Self>) {
        for id in std::mem::take(&mut self.matches.painted).into_keys() {
            if let Some(state) = self.markdown.get(&id) {
                state.update(cx, |state, cx| state.clear_range_highlights(cx));
            }
        }
    }

    /// Paints the matches and the selected text of one Markdown view, when its text, the
    /// search or the selection changed. `key` names the view; thoughts are not searched.
    pub(super) fn mark_message(
        &mut self,
        key: &str,
        item: &str,
        part: &str,
        state: &Entity<TextViewState>,
        cx: &mut Context<Self>,
    ) {
        let query = self.find_query(cx).filter(|_| part.is_empty());
        let text = state.read(cx).rendered_text();
        let selected = self.selecting.paint.range(item, part, text.source().len());
        super::rich::set_selected(state.entity_id(), selected.clone(), cx);
        if query.is_none() && selected.is_none() {
            if self.matches.painted.remove(key).is_some() {
                state.update(cx, |state, cx| state.clear_range_highlights(cx));
            }
            return;
        }
        let painted = Painted {
            text,
            active: self.active_in(item).filter(|_| query.is_some()),
            query,
            selected,
        };
        if self.matches.painted.get(key) == Some(&painted) {
            return;
        }
        let mut highlights = Vec::new();
        if let Some(query) = &painted.query {
            let ranges = written_matches(&painted.text, query);
            for (range, background, foreground) in marks(ranges, painted.active, cx) {
                let mark = RangeHighlight::new(range, background);
                highlights
                    .push(foreground.map_or(mark.clone(), |color| mark.with_foreground(color)));
            }
        }
        // Later highlights paint over earlier ones, so the selection shows through matches.
        if let Some(range) = painted
            .selected
            .clone()
            .and_then(|source| painted.text.range_for_source(source))
        {
            highlights.push(RangeHighlight::new(
                range,
                self.selecting.paint.background(),
            ));
        }
        state.update(cx, |state, cx| {
            // The ranges come from this very text, so they are valid.
            let _ = state.set_range_highlights(highlights, cx);
        });
        self.matches.painted.insert(key.to_owned(), painted);
    }

    /// The styled matches of a plain-text message.
    pub(super) fn mark_text(
        &self,
        id: &str,
        text: &str,
        cx: &App,
    ) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
        let Some(query) = self.find_query(cx) else {
            return Vec::new();
        };
        marks(find::ranges(text, &query), self.active_in(id), cx)
            .into_iter()
            .map(|(range, background, color)| {
                let style = HighlightStyle {
                    background_color: Some(background),
                    color,
                    ..Default::default()
                };
                (range, style)
            })
            .collect()
    }

    pub(super) fn active_in(&self, id: &str) -> Option<usize> {
        self.matches
            .active
            .as_ref()
            .filter(|active| active.item_id == id)
            .map(|active| active.occurrence)
    }

    fn reveal_match(
        &mut self,
        occurrence: Option<Occurrence>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(occurrence) = occurrence else {
            self.cancel_jump();
            self.matches.active = None;
            cx.notify();
            return;
        };
        self.jump(occurrence.ordinal, window, cx, move |this, window, cx| {
            let Some(row) = this.unfold(&occurrence.item_id, cx) else {
                return;
            };
            this.matches.line.set(None);
            this.matches.shown += 1;
            this.matches.active = Some(occurrence);
            this.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
            let settle = Settle {
                seq: this.jumps.get(),
                row,
                frames: 0,
                revealed: false,
            };
            this.settle_later(settle, window, cx);
            cx.notify();
        });
    }

    fn settle_later(&mut self, settle: Settle, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_next_frame(window, move |this, window, cx| {
            this.settle(settle, window, cx)
        });
    }

    /// Centres the active match once its row is drawn.
    fn settle(&mut self, mut settle: Settle, window: &mut Window, cx: &mut Context<Self>) {
        if settle.seq != self.jumps.get() {
            return;
        }
        let Some(active) = self.matches.active.clone() else {
            return;
        };
        settle.frames += 1;
        let markdown = self.markdown.get(&active.item_id);
        let mut found = None;
        let mut searchable = true;
        if settle.frames >= 2 {
            match (&markdown, self.find_query(cx)) {
                (Some(state), Some(query)) if !state.read(cx).is_parsing() => {
                    let text = state.read(cx).rendered_text();
                    let ranges = written_matches(&text, &query);
                    match ranges.get(active.occurrence.min(ranges.len().saturating_sub(1))) {
                        Some(range) if !settle.revealed => {
                            // Scrolls the list until the line shows; the next frames centre it.
                            let range = range.clone();
                            settle.revealed = true;
                            state.update(cx, |state, cx| {
                                let _ = state.reveal_range(range, cx);
                            });
                        }
                        Some(range) => {
                            let start = range.start;
                            let state = state.read(cx);
                            found = find::source_offset(text.source(), start, |end| {
                                text.range_for_source(0..end).map(|range| range.end)
                            })
                            .and_then(|offset| {
                                state.bounds_for_source_offset(offset, CaretAffinity::Downstream)
                            });
                        }
                        // The match is in markup that is not drawn, such as a link's address.
                        None => searchable = false,
                    }
                }
                (Some(_), _) => {}
                (None, _) => found = self.matches.line.get(),
            }
        }
        if found.is_none() && searchable && settle.frames < FRAMES {
            cx.notify();
            self.settle_later(settle, window, cx);
            return;
        }
        if let Some(bounds) = found.or_else(|| self.list.bounds_for_item(settle.row)) {
            self.center(bounds, cx);
        }
    }

    fn center(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        let viewport = self.list.viewport_bounds();
        let height = bounds.size.height.min(viewport.size.height);
        let top = viewport.top() + (viewport.size.height - height) / 2.;
        self.list.scroll_by(bounds.top() - top);
        cx.notify();
    }

    /// Opens whatever folds the item away, and returns its row.
    fn unfold(&mut self, item_id: &str, cx: &mut Context<Self>) -> Option<usize> {
        let (mut row, tucked) = self.row_of(item_id, cx)?;
        let query = self.find_query(cx);
        let folded = self
            .thread(self.model.read(cx))
            .and_then(|thread| thread.timeline().0.iter().find(|item| item.id == item_id))
            .is_some_and(|item| match &item.kind {
                ItemKind::UserMessage { .. } => true,
                ItemKind::ToolCall(call) => {
                    query.is_some_and(|query| !find::in_title(call, &query))
                }
                _ => false,
            });
        match tucked {
            Some(Tucked::Fold(id)) => {
                self.expanded.insert(id);
                self.remember_folds(cx);
                self.rebuild(cx);
                row = self.row_of(item_id, cx)?.0;
            }
            Some(Tucked::Earlier(key)) => {
                self.expanded.insert(key);
            }
            None => {}
        }
        if folded {
            self.expanded.insert(item_id.to_owned());
        }
        self.list.remeasure_items(row..row + 1);
        Some(row)
    }

    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selection_text(window, cx);
        let prefill = find::prefill(&selected).map(str::to_owned);
        // The search box takes the selection, as focusing one does in a browser.
        gpui_kit::base::TextSelection::clear(window, cx);
        self.clear_selection(cx);
        self.hide_quote_bar(cx);
        let thread = self.thread_id.clone();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| store.open_find(&thread, prefill, None))
        });
    }
}

/// The matches in a Markdown view's text, leaving out the formulas and diagrams it draws.
fn written_matches(text: &RenderedText, query: &str) -> Vec<std::ops::Range<usize>> {
    let hidden: Vec<_> = find::drawn(text.source())
        .into_iter()
        .filter_map(|source| text.range_for_source(source))
        .collect();
    find::ranges_outside(text.as_str(), query, &hidden)
}

/// Each match with its background and, for the active one, text colour.
fn marks(
    ranges: Vec<std::ops::Range<usize>>,
    active: Option<usize>,
    cx: &App,
) -> Vec<(std::ops::Range<usize>, Hsla, Option<Hsla>)> {
    let active = active.map(|n| n.min(ranges.len().saturating_sub(1)));
    let warning = theme::color(cx, "warning");
    let foreground = theme::color(cx, "foreground");
    ranges
        .into_iter()
        .enumerate()
        .map(|(at, range)| {
            if Some(at) == active {
                (range, warning.opacity(0.7), Some(foreground))
            } else {
                (range, warning.opacity(0.3), None)
            }
        })
        .collect()
}

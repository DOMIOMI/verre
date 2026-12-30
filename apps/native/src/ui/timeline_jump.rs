//! Moving to an item anywhere in a thread: loading the history that holds it, finding its row
//! and reading which rows are in view.

use gpui_kit::*;
use verre_client::timeline::{self, Segment};

use super::timeline::TimelineView;

/// A row is in view once more than this much of it shows.
const SLIVER: f32 = 4.;

/// What keeps an item of a row out of view, by its `expanded` entry.
pub(super) enum Tucked {
    /// A closed fold.
    Fold(String),
    /// The older steps of a running group.
    Earlier(String),
}

impl TimelineView {
    /// Abandons a jump that has not landed.
    pub(super) fn cancel_jump(&mut self) {
        self.jumps.set(self.jumps.get() + 1);
    }

    /// Loads through the item with this ordinal, then runs `then` unless a later jump or a
    /// cancel replaced this one.
    pub(super) fn jump(
        &mut self,
        ordinal: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.cancel_jump();
        self.scroll.upward.set(false);
        let (jumps, seq) = (self.jumps.clone(), self.jumps.get());
        let (sender, loaded) = tokio::sync::oneshot::channel();
        let thread = self.thread_id.clone();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                let jumps = jumps.clone();
                store.load_through(
                    &thread,
                    ordinal,
                    move || jumps.get() == seq,
                    move |_| {
                        let _ = sender.send(());
                    },
                )
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            if loaded.await.is_err() {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if this.jumps.get() == seq {
                    this.refresh(cx);
                    then(this, window, cx);
                }
            });
        })
        .detach();
    }

    /// The row showing the item, and what hides it there.
    pub(super) fn row_of(&self, item_id: &str, cx: &App) -> Option<(usize, Option<Tucked>)> {
        let (items, _) = self.thread(self.model.read(cx))?.timeline();
        let is = |at: &usize| items.get(*at).is_some_and(|item| item.id == item_id);
        self.timeline
            .segments
            .iter()
            .enumerate()
            .find_map(|(row, segment)| match segment {
                Segment::Item { at, .. } => is(at).then_some((row, None)),
                Segment::Steps {
                    items: steps,
                    limit,
                } => {
                    let position = steps.iter().position(is)?;
                    let key = timeline::earlier_key(&items.get(steps[0])?.id);
                    let earlier = timeline::earlier_steps(steps.len(), *limit);
                    let tucked = position < earlier && !self.expanded.contains(&key);
                    Some((row, tucked.then_some(Tucked::Earlier(key))))
                }
                // An open fold lists its items in rows of their own.
                Segment::Fold {
                    id,
                    items: folded,
                    open,
                    ..
                } => {
                    if id == item_id {
                        Some((row, None))
                    } else {
                        (!open && folded.iter().any(is))
                            .then(|| (row, Some(Tucked::Fold(id.clone()))))
                    }
                }
            })
    }
    /// The first and last rows with something in view.
    pub(super) fn visible_rows(&self) -> Option<(usize, usize)> {
        let viewport = self.list.viewport_bounds();
        let mut row = self.list.logical_scroll_top().item_ix;
        let mut shown: Option<(usize, usize)> = None;
        while let Some(bounds) = self.list.bounds_for_item(row) {
            if bounds.top() >= viewport.bottom() - px(SLIVER) {
                break;
            }
            if bounds.bottom() > viewport.top() + px(SLIVER) {
                shown = Some((shown.map_or(row, |(first, _)| first), row));
            }
            row += 1;
        }
        shown
    }

    /// The ordinal a row starts at.
    pub(super) fn row_ordinal(&self, row: usize, cx: &App) -> Option<u64> {
        let (items, _) = self.thread(self.model.read(cx))?.timeline();
        let at = *self.timeline.segments.get(row)?.items().first()?;
        items.get(at).map(|item| item.ordinal)
    }

    /// Where the reader is; past the end when nothing is drawn yet.
    pub(super) fn reading_ordinal(&self, cx: &App) -> u64 {
        self.visible_rows()
            .and_then(|(first, _)| self.row_ordinal(first, cx))
            .unwrap_or(u64::MAX)
    }
}

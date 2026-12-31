//! Following, reading positions, older pages and scroll keys of a timeline
//! (`apps/web/src/components/chat/timelineScroll.ts` and `Timeline.tsx`).

use std::{cell::Cell, collections::HashMap, rc::Rc, time::Duration};

use gpui_kit::component::{
    Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::*;
use verre_client::store::Paged;

use super::timeline::TimelineView;
use super::timeline_jump::Tucked;
use super::widgets::dp;

/// "At the bottom" means within this many design pixels.
const BOTTOM_SLACK: f32 = 48.;
/// Older pages read to find a remembered position again.
const BACKFILL_PAGES: u8 = 3;
/// Older pages read to fill a short latest page.
const PREFILL_PAGES: u8 = 3;
/// What the older button and its spacing add above the first row.
const OLDER_HEADER: f32 = 56.;
/// Rows from the top at which older history is read.
pub const PREFETCH_ROWS: usize = 6;

/// Which way to read more history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toward {
    Older,
    Newer,
}

/// The history that can be read now.
#[derive(Clone, Copy)]
pub struct Reach {
    /// The reader heads up and older history remains.
    pub older: bool,
    /// Older history fits beside the latest messages, or they are not loaded anyway.
    pub keeps_latest: bool,
    /// The reader does not head up and newer history remains. In a window too short to scroll
    /// the two directions would otherwise keep replacing each other.
    pub newer: bool,
}

/// The page to read when `first` to `last` of `rows` are in view. A reader who still sees the
/// end does not lose it to older history without scrolling for it.
pub fn next_page((first, last): (usize, usize), rows: usize, reach: Reach) -> Option<Toward> {
    let near_end = last + PREFETCH_ROWS >= rows;
    if reach.older && first < PREFETCH_ROWS && (reach.keeps_latest || !near_end) {
        return Some(Toward::Older);
    }
    (reach.newer && near_end).then_some(Toward::Newer)
}

/// Where the reader was in one thread, kept in memory only.
#[derive(Clone, PartialEq)]
struct Position {
    following: bool,
    anchor: Option<String>,
    offset: Pixels,
    row: usize,
    /// The height of a row on average, which sizes the scrollbar when the thread is opened again.
    row_height: Pixels,
}

#[derive(Default)]
struct Positions(HashMap<String, Position>);

impl Global for Positions {}

/// The timeline last pressed or wheeled, which takes scroll keys while nothing has the focus.
#[derive(Default)]
pub struct Touched(pub Option<WeakEntity<TimelineView>>);

impl Global for Touched {}

pub struct Scroll {
    pub focus: FocusHandle,
    restored: bool,
    backfill: u8,
    prefilled: u8,
    /// An older page failed or was empty: only the button asks again.
    stalled: Rc<Cell<bool>>,
    pub has_older: bool,
    pub loading_older: bool,
    last_top: (usize, Pixels),
    /// Whether the reader last scrolled up. Rows too few to scroll count as following the end
    /// whatever the reader does, so reading back goes by this.
    pub upward: Rc<Cell<bool>>,
    /// The top of the view as a mouse button went down here, maybe on the scrollbar.
    pressed_top: Option<(usize, Pixels)>,
    pub zoom: f32,
    pub autoscroll: Option<Autoscroll>,
}

/// Middle-click scrolling, which the web gets from the browser: the further the pointer is from
/// where it was pressed, the faster.
pub struct Autoscroll {
    pub origin: Point<Pixels>,
    pub pointer: Point<Pixels>,
    _tick: Task<()>,
}

impl Scroll {
    pub fn new(cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle(),
            restored: false,
            backfill: 0,
            prefilled: 0,
            stalled: Rc::default(),
            has_older: false,
            loading_older: false,
            last_top: (0, px(0.)),
            upward: Rc::default(),
            pressed_top: None,
            zoom: 1.,
            autoscroll: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    LineUp,
    LineDown,
    PageUp,
    PageDown,
    Top,
    Bottom,
}

/// The scroll a key asks for, by the web's rules.
pub fn step(keystroke: &Keystroke) -> Option<Step> {
    let m = keystroke.modifiers;
    if m.alt {
        return None;
    }
    let plain = !m.control && !m.platform && !m.shift;
    let meta = m.platform && !m.control && !m.shift;
    let ctrl = m.control && !m.platform && !m.shift;
    match keystroke.key.as_str() {
        "space" if !m.control && !m.platform => Some(if m.shift {
            Step::PageUp
        } else {
            Step::PageDown
        }),
        "pageup" if plain => Some(Step::PageUp),
        "pagedown" if plain => Some(Step::PageDown),
        "home" if plain || ctrl => Some(Step::Top),
        "end" if plain || ctrl => Some(Step::Bottom),
        "up" if plain => Some(Step::LineUp),
        "down" if plain => Some(Step::LineDown),
        "up" if meta => Some(Step::LineUp),
        "down" if meta => Some(Step::LineDown),
        _ => None,
    }
}

/// The item a row key stands for; rows that are not items have none.
fn item_of(key: &str) -> Option<&str> {
    match key {
        "outgoing" | "working" | "newer" => None,
        key => Some(key.strip_prefix("g:").unwrap_or(key)),
    }
}

impl TimelineView {
    fn first_item(&self, cx: &App) -> Option<String> {
        let (items, _) = self.thread(self.model.read(cx))?.timeline();
        items.first().map(|item| item.id.clone())
    }

    pub(super) fn load_older(&mut self, keep_latest: bool, cx: &mut Context<Self>) {
        let id = self.thread_id.clone();
        let first = self.first_item(cx);
        let (stalled, drawn) = (self.scroll.stalled.clone(), self.turns.drawn.clone());
        let (list, upward) = (self.list.clone(), self.scroll.upward.clone());
        let restoring = !self.scroll.restored;
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                let thread = id.clone();
                store.load_older(
                    &id,
                    // Going back to the latest messages meanwhile must not lose them.
                    move || keep_latest || restoring || upward.get() || !list.is_following_tail(),
                    keep_latest,
                    move |store, paged| {
                        let unmoved = store
                            .open
                            .get(&thread)
                            .and_then(|t| t.timeline().0.first().map(|item| &item.id))
                            == first.as_ref();
                        if paged == Paged::Failed || (paged == Paged::Loaded && unmoved) {
                            stalled.set(true);
                        }
                        // A page folded into the rows already there changes none of them.
                        drawn.take();
                    },
                )
            })
        });
    }

    pub(super) fn may_read_older(&self) -> bool {
        self.scroll.upward.get()
            && self.scroll.restored
            && self.scroll.has_older
            && !self.scroll.stalled.get()
    }

    /// Reads older history as the reader nears the top.
    pub(super) fn near_top_reached(&mut self, cx: &mut Context<Self>) {
        if self.may_read_older() {
            self.load_older(false, cx);
        }
    }

    /// Whether the end of the latest row is within the slack of the viewport's bottom.
    pub(super) fn at_bottom(&self) -> bool {
        if self.list.is_following_tail() {
            return true;
        }
        let Some(last) = self.rows().checked_sub(1) else {
            return true;
        };
        self.visible_rows().is_some_and(|(_, seen)| seen == last)
            && self.list.bounds_for_item(last).is_some_and(|bounds| {
                bounds.bottom() - self.list.viewport_bounds().bottom()
                    < px(BOTTOM_SLACK * self.scroll.zoom)
            })
    }

    pub(super) fn follow(&mut self) {
        self.scroll.restored = true;
        self.scroll.upward.set(false);
        self.list.set_follow_mode(FollowMode::Tail);
        self.list.scroll_to_end();
    }

    /// Following resumes when the reader comes down to within the slack of the end.
    pub(super) fn after_scroll(&mut self, cx: &mut Context<Self>) {
        self.scroll.restored = true;
        let top = self.list.logical_scroll_top();
        let now = (top.item_ix, top.offset_in_item);
        let down = now > self.scroll.last_top;
        self.scroll.last_top = now;
        if down && !self.list.is_following_tail() && !self.detached() && self.at_bottom() {
            self.follow();
        }
        cx.notify();
    }

    pub(super) fn mouse_pressed(&mut self) {
        let top = self.list.logical_scroll_top();
        self.scroll.pressed_top = Some((top.item_ix, top.offset_in_item));
    }

    /// Dragging the scrollbar moves the list without telling anyone.
    pub(super) fn mouse_released(&mut self, cx: &mut Context<Self>) {
        let Some(pressed) = self.scroll.pressed_top.take() else {
            return;
        };
        let top = self.list.logical_scroll_top();
        let released = (top.item_ix, top.offset_in_item);
        // Pages read meanwhile only move the rows down, so a lower index is the reader's doing.
        if !self.list.is_following_tail() && released < pressed {
            self.scroll.upward.set(true);
            if top.item_ix < PREFETCH_ROWS {
                self.near_top_reached(cx);
            }
        } else if released > pressed
            && self.list.max_offset_for_scrollbar().y > px(0.)
            && self.at_bottom()
        {
            self.scroll.upward.set(false);
        }
        self.after_scroll(cx);
    }

    pub fn scroll_step(&mut self, step: Step, cx: &mut Context<Self>) {
        let viewport = self.list.viewport_bounds().size.height;
        let line = px(40. * self.scroll.zoom);
        let page = (viewport * 0.875).max(viewport - line);
        // While following, the offset may name the end of the content rather than the view.
        let max = self.list.max_offset_for_scrollbar().y;
        let current = -self.list.scroll_px_offset_for_scrollbar().y;
        let by = |delta: Pixels| (current.min(max) + delta).max(px(0.)) - current;
        self.scroll.restored = true;
        let up = matches!(step, Step::LineUp | Step::PageUp | Step::Top);
        self.scroll.upward.set(up);
        match step {
            Step::LineUp => self.list.scroll_by(by(-line)),
            Step::PageUp => self.list.scroll_by(by(-page)),
            Step::Top => self.list.scroll_to(ListOffset::default()),
            Step::LineDown if !self.list.is_following_tail() => self.list.scroll_by(by(line)),
            Step::PageDown if !self.list.is_following_tail() => self.list.scroll_by(by(page)),
            Step::Bottom if self.detached() => self.list.scroll_to_end(),
            Step::Bottom => self.follow(),
            Step::LineDown | Step::PageDown => {}
        }
        if self.list.logical_scroll_top().item_ix < PREFETCH_ROWS {
            self.near_top_reached(cx);
        }
        self.after_scroll(cx);
    }

    pub(super) fn start_autoscroll(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        // Only where there is history above to go to.
        let top = self.list.logical_scroll_top();
        let above = self.list.scroll_px_offset_for_scrollbar().y < px(-1.);
        if !above && top.item_ix == 0 && !self.scroll.has_older {
            return;
        }
        let tick = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if this
                    .update(cx, |this, cx| this.autoscroll_step(cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.scroll.autoscroll = Some(Autoscroll {
            origin: at,
            pointer: at,
            _tick: tick,
        });
        cx.notify();
    }

    fn autoscroll_step(&mut self, cx: &mut Context<Self>) {
        let Some(auto) = &self.scroll.autoscroll else {
            return;
        };
        let away = auto.pointer.y - auto.origin.y;
        let dead = px(8. * self.scroll.zoom);
        if away.abs() <= dead {
            return;
        }
        let delta = (away - dead * away.signum()) * 0.15;
        self.nudge(delta, cx);
    }

    /// Scrolls by `delta` for a held pointer, reading older history near the top.
    pub(super) fn nudge(&mut self, delta: Pixels, cx: &mut Context<Self>) {
        if delta < px(0.) || !self.list.is_following_tail() {
            self.scroll.upward.set(delta < px(0.));
            let max = self.list.max_offset_for_scrollbar().y;
            let current = -self.list.scroll_px_offset_for_scrollbar().y;
            self.list
                .scroll_by((current.min(max) + delta).max(px(0.)) - current);
            if self.list.logical_scroll_top().item_ix < PREFETCH_ROWS {
                self.near_top_reached(cx);
            }
            self.after_scroll(cx);
        }
    }

    pub(super) fn stop_autoscroll(&mut self, cx: &mut Context<Self>) -> bool {
        let stopped = self.scroll.autoscroll.take().is_some();
        if stopped {
            cx.notify();
        }
        stopped
    }

    /// Scroll keys while the focus is inside the timeline.
    pub(super) fn scroll_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typing = window
            .context_stack()
            .iter()
            .any(|context| context.contains("Input"));
        if event.keystroke.key == "escape" && self.stop_autoscroll(cx) {
            cx.stop_propagation();
            return;
        }
        // Space on a focused row or button presses it.
        let pressing = event.keystroke.key == "space" && !self.scroll.focus.is_focused(window);
        if typing || pressing || window.has_active_dialog(cx) {
            return;
        }
        let keys = &event.keystroke;
        if keys.key == "a"
            && keys.modifiers.secondary(cx)
            && !keys.modifiers.shift
            && !keys.modifiers.alt
        {
            cx.stop_propagation();
            self.select_all(window, cx);
            self.selection_released(Point::default(), window, cx);
            return;
        }
        if keys.key == "escape" && self.clear_selection(cx) {
            cx.stop_propagation();
            return;
        }
        if let Some(step) = step(&event.keystroke) {
            cx.stop_propagation();
            self.scroll_step(step, cx);
        }
    }

    /// "Load older messages", above the first row while history remains.
    pub(super) fn older_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.scroll.has_older {
            return None;
        }
        let loading = self.scroll.loading_older;
        let label = self.model.read(cx).store.tr(if loading {
            "thread.loadingOlder"
        } else {
            "thread.loadOlder"
        });
        Some(
            div()
                .pb(dp(16.))
                .flex()
                .justify_center()
                .child(
                    Button::new("load-older")
                        .ghost()
                        .xsmall()
                        .label(label)
                        .loading(loading)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.scroll.stalled.set(false);
                            this.scroll.restored = true;
                            this.scroll.upward.set(true);
                            this.near_top_reached(cx);
                        })),
                )
                .into_any_element(),
        )
    }

    /// A short latest page is filled up to two screens, a few pages at most, without leaving
    /// the end.
    pub(super) fn prefill(&mut self, cx: &mut Context<Self>) {
        if !self.list.is_following_tail()
            || self.detached()
            || !self.scroll.has_older
            || self.scroll.loading_older
            || self.scroll.stalled.get()
            || self.scroll.prefilled >= PREFILL_PAGES
        {
            return;
        }
        let Some((first, last)) = self.visible_rows() else {
            return;
        };
        // Rows above the view are not all measured: they count as at most one more screen
        // when they are fewer than the rows in view.
        let short = self.list.max_offset_for_scrollbar().y
            < self.list.viewport_bounds().size.height
            && first <= last - first;
        if short {
            self.scroll.prefilled += 1;
            self.load_older(true, cx);
        }
    }

    fn average_height(&self) -> Pixels {
        let content =
            self.list.max_offset_for_scrollbar().y + self.list.viewport_bounds().size.height;
        content / self.rows().max(1) as f32
    }

    pub(super) fn remembered_height(&self, cx: &App) -> Option<Pixels> {
        let position = cx.try_global::<Positions>()?.0.get(&self.thread_id)?;
        Some(position.row_height).filter(|height| *height > px(0.))
    }

    /// Notes where the reader is, for when the thread is opened again.
    pub(super) fn remember(&self, cx: &mut App) {
        if !self.scroll.restored {
            return;
        }
        let following = self.list.is_following_tail();
        let top = self.list.logical_scroll_top();
        let position = Position {
            following,
            anchor: (!following)
                .then(|| self.key(top.item_ix).and_then(item_of))
                .flatten()
                .map(str::to_owned),
            offset: top.offset_in_item,
            row: top.item_ix,
            row_height: self.average_height(),
        };
        let positions = &mut cx.default_global::<Positions>().0;
        if positions.get(&self.thread_id) != Some(&position) {
            positions.insert(self.thread_id.clone(), position);
        }
    }

    /// Returns to the remembered place once the rows are there, reading older pages for it.
    pub(super) fn restore(&mut self, cx: &mut Context<Self>) {
        if self.scroll.restored || self.rows() == 0 {
            return;
        }
        let position = cx
            .try_global::<Positions>()
            .and_then(|positions| positions.0.get(&self.thread_id).cloned());
        let Some(position) = position.filter(|position| !position.following) else {
            self.scroll.restored = true;
            return;
        };
        if let Some(anchor) = &position.anchor
            && let Some((row, _)) = self.row_of(anchor, cx)
        {
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: position.offset,
            });
            self.scroll.restored = true;
            return;
        }
        if position.anchor.is_some() && self.scroll.has_older && !self.scroll.stalled.get() {
            if self.scroll.loading_older {
                return;
            }
            if self.scroll.backfill < BACKFILL_PAGES {
                self.scroll.backfill += 1;
                let view = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = view.update(cx, |this, cx| this.load_older(false, cx));
                });
                return;
            }
        }
        self.list.scroll_to(ListOffset {
            item_ix: position.row.min(self.rows() - 1),
            offset_in_item: px(0.),
        });
        self.scroll.restored = true;
    }

    /// The row at the top of a reader who is not following, before the rows change.
    pub(super) fn anchor(&self) -> Option<(String, ListOffset)> {
        if !self.scroll.restored || self.list.is_following_tail() {
            return None;
        }
        let top = self.list.logical_scroll_top();
        Some((self.key(top.item_ix)?.to_owned(), top))
    }

    /// Keeps the reader on the same message when rows were added or regrouped above it.
    pub(super) fn reanchor(
        &mut self,
        (key, top): (String, ListOffset),
        had_older: bool,
        cx: &mut Context<Self>,
    ) {
        let now = self.list.logical_scroll_top();
        // The first row also held the older button, which it loses when rows go above it.
        let moved_from_first = had_older && top.item_ix == 0 && now.item_ix > 0;
        if self.key(now.item_ix) == Some(key.as_str()) && !moved_from_first {
            return;
        }
        let Some((row, tucked)) = item_of(&key).and_then(|id| self.row_of(id, cx)) else {
            return;
        };
        // A reader inside steps that just folded lands on the line that now holds them.
        let mut offset = match tucked {
            Some(Tucked::Fold(_)) => px(0.),
            _ => top.offset_in_item,
        };
        if had_older && top.item_ix == 0 && row > 0 {
            offset = (offset - px(OLDER_HEADER * self.scroll.zoom)).max(px(0.));
        }
        self.list.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: offset,
        });
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: the kit exports its own `test` attribute.
    use super::{PREFETCH_ROWS, Reach, Step, Toward, next_page, step};
    use gpui_kit::Keystroke;

    fn press(source: &'static str) -> Option<Step> {
        step(&Keystroke::parse(source).unwrap())
    }

    #[test]
    fn history_is_read_one_way_at_a_time() {
        let reach = |older, keeps_latest, newer| Reach {
            older,
            keeps_latest,
            newer,
        };
        // A long run of folded steps is one row, however many pages it takes.
        assert_eq!(
            next_page((0, 1), 2, reach(true, true, false)),
            Some(Toward::Older)
        );
        assert_eq!(next_page((0, 1), 2, reach(false, true, false)), None);
        assert_eq!(next_page((0, 1), 2, reach(true, false, false)), None);
        assert_eq!(
            next_page((0, 1), 2, reach(false, true, true)),
            Some(Toward::Newer)
        );
        let far = 3 * PREFETCH_ROWS;
        assert_eq!(
            next_page((0, 2), far, reach(true, false, false)),
            Some(Toward::Older)
        );
        assert_eq!(
            next_page((PREFETCH_ROWS, far - 1), far, reach(true, true, false)),
            None
        );
        assert_eq!(
            next_page((PREFETCH_ROWS, far - 1), far, reach(false, true, true)),
            Some(Toward::Newer)
        );
    }

    #[test]
    fn scroll_keys_follow_the_web() {
        assert_eq!(press("space"), Some(Step::PageDown));
        assert_eq!(press("shift-space"), Some(Step::PageUp));
        assert_eq!(press("ctrl-home"), Some(Step::Top));
        assert_eq!(press("end"), Some(Step::Bottom));
        assert_eq!(press("up"), Some(Step::LineUp));
        for other in [
            "alt-up",
            "shift-up",
            "ctrl-up",
            "ctrl-space",
            "shift-home",
            "a",
        ] {
            assert_eq!(press(other), None, "{other}");
        }
    }
}

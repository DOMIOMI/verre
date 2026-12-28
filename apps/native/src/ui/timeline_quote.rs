//! Quoting text selected in an agent answer, with a small bar beside the selection
//! (`apps/web/src/components/chat/SelectionActions.tsx`).

use std::{cell::Cell, rc::Rc};

use gpui_kit::base::text::CaretAffinity;
use gpui_kit::base::{ElementExt as _, TextSelection};
use gpui_kit::component::text::TextViewState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    quote::{self, SelectedPart},
    timeline::Segment,
};
use verre_proto::ItemKind;

use super::timeline::{TimelineEvent, TimelineView};
use super::widgets::{self, dp};
use crate::{model::ModelEvent, theme};

const GAP: f32 = 6.;
const EDGE: f32 = 8.;

#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Quote,
    Side,
}

pub struct Quoting {
    /// The answer whose selection the bar acts on.
    shown: Option<String>,
    /// Whether the last frame drew the bar; keys and presses reach it only then.
    visible: bool,
    /// Where the bar was last drawn.
    bar: Rc<Cell<Bounds<Pixels>>>,
    quote: FocusHandle,
    side: FocusHandle,
}

impl Quoting {
    pub fn new(cx: &mut App) -> Self {
        Self {
            shown: None,
            visible: false,
            bar: Rc::default(),
            quote: cx.focus_handle().tab_stop(true),
            side: cx.focus_handle().tab_stop(true),
        }
    }
}

/// The selected text as rendered, which is what a quote repeats.
fn rendered(state: &TextViewState) -> String {
    let text = state.rendered_text();
    state
        .selected_source_range()
        .and_then(|source| text.range_for_source(source))
        .and_then(|range| text.as_str().get(range).map(str::to_owned))
        .unwrap_or_else(|| state.selected_text())
}

impl TimelineView {
    /// What is selected, one part per message. Text selected outside the answers in view is a
    /// part of its own, so it is never silently left out.
    fn selected_parts(&self, window: &mut Window, cx: &mut App) -> Vec<SelectedPart> {
        let all = TextSelection::selected_text(window, cx);
        if all.trim().is_empty() {
            return Vec::new();
        }
        let mut parts = Vec::new();
        let mut covered = String::new();
        if let (Some((first, last)), Some(thread)) =
            (self.visible_rows(), self.thread(self.model.read(cx)))
        {
            let (items, _) = thread.timeline();
            for segment in self
                .timeline
                .segments
                .iter()
                .skip(first)
                .take(last + 1 - first)
            {
                let at = match segment {
                    Segment::Item(at) => std::slice::from_ref(at),
                    Segment::Group { items: group, .. } => group,
                };
                for item in at.iter().filter_map(|&i| items.get(i)) {
                    if !matches!(item.kind, ItemKind::AgentMessage { .. }) {
                        continue;
                    }
                    let Some(state) = self.markdown.get(&item.id) else {
                        continue;
                    };
                    let state = state.read(cx);
                    let selected = state.selected_text();
                    if !selected.trim().is_empty() {
                        covered.push_str(&selected);
                        parts.push(SelectedPart {
                            item_id: item.id.clone(),
                            answer: true,
                            text: rendered(state),
                        });
                    }
                }
            }
        }
        if covered.trim() != all.trim() {
            parts.push(SelectedPart {
                item_id: String::new(),
                answer: false,
                text: all,
            });
        }
        parts
    }

    /// The text of the selection as shown, to seed the find bar.
    pub(super) fn selection_text(&self, window: &mut Window, cx: &mut App) -> String {
        match self.selected_parts(window, cx).as_slice() {
            [part] => part.text.clone(),
            _ => TextSelection::selected_text(window, cx),
        }
    }

    /// Whether quoting and side questions are on offer for this thread.
    fn offers(&self, cx: &App) -> (bool, bool) {
        let store = &self.model.read(cx).store;
        let resumable = store
            .threads
            .get(&self.thread_id)
            .or_else(|| store.open.get(&self.thread_id).map(|o| &o.summary))
            .is_some_and(|summary| summary.resumable);
        (resumable, store.can_ask_side(&self.thread_id))
    }

    pub(super) fn hide_quote_bar(&mut self, cx: &mut Context<Self>) -> bool {
        let shown = self.quoting.shown.take().is_some();
        self.quoting.visible = false;
        if shown {
            cx.notify();
        }
        shown
    }

    pub(super) fn quote_bar_shown(&self) -> bool {
        self.quoting.visible
    }

    pub(super) fn quote_bar_focused(&self, window: &Window, cx: &App) -> bool {
        self.quoting.quote.contains_focused(window, cx)
            || self.quoting.side.contains_focused(window, cx)
    }

    /// Moves keyboard focus to the bar's first button.
    pub(super) fn focus_quote_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (quote, _) = self.offers(cx);
        let handle = if quote {
            &self.quoting.quote
        } else {
            &self.quoting.side
        };
        window.focus(handle, cx);
    }

    /// A press outside the bar hides it; the selection it starts shows it again.
    pub(super) fn press_outside_bar(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.quoting.shown.is_some() && !self.over_bar(position) {
            self.hide_quote_bar(cx);
        }
    }

    fn over_bar(&self, position: Point<Pixels>) -> bool {
        self.quoting.visible && self.quoting.bar.get().contains(&position)
    }

    /// Shows the bar once the selection a released pointer made has been drawn.
    pub(super) fn selection_released(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.primary || self.over_bar(position) {
            return;
        }
        cx.on_next_frame(window, |_, window, cx| {
            cx.on_next_frame(window, |this, window, cx| {
                let (quote, side) = this.offers(cx);
                let parts = this.selected_parts(window, cx);
                let shown = ((quote || side) && quote::quote_block(&parts).is_some())
                    .then(|| parts[0].item_id.clone());
                if shown != this.quoting.shown {
                    this.quoting.shown = shown;
                    cx.notify();
                }
            });
            cx.notify();
        });
    }

    /// Takes the selection as it is now, since it can change after the bar appeared, and acts on
    /// it. A selection that no longer fits is left alone.
    fn take_selection(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let parts = self.selected_parts(window, cx);
        self.hide_quote_bar(cx);
        let Some(block) = quote::quote_block(&parts) else {
            return false;
        };
        TextSelection::clear(window, cx);
        if let Some(state) = self.markdown.get(&parts[0].item_id) {
            state.update(cx, |state, cx| state.clear_selection(cx));
        }
        match ask {
            Ask::Quote => cx.emit(TimelineEvent::Quote(block)),
            Ask::Side => {
                let thread = self.thread_id.clone();
                self.model.update(cx, |model, cx| {
                    model.act(cx, |store| store.quote_aside(&thread, &block));
                    cx.emit(ModelEvent::FocusSide(thread));
                });
            }
        }
        true
    }

    /// The quote shortcut: quotes a valid selection without the bar.
    pub(super) fn quote_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.offers(cx).0 && self.take_selection(Ask::Quote, window, cx)
    }

    pub(super) fn quote_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let bar = self.place_quote_bar(window, cx);
        // A scroll repaints the selection a frame late, so a bar that just lost it looks again.
        if std::mem::replace(&mut self.quoting.visible, bar.is_some()) && bar.is_none() {
            window.request_animation_frame();
        }
        bar
    }

    /// The bar under the selection's end, or above its start when there is no room.
    fn place_quote_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.quoting.shown.clone()?;
        let (quote, side) = self.offers(cx);
        let state = self.markdown.get(&id)?;
        let state = state.read(cx);
        let source = state.selected_source_range()?;
        let viewport = self.list.viewport_bounds();
        let visible = |line: &Bounds<Pixels>| {
            line.bottom() > viewport.top() && line.top() < viewport.bottom()
        };
        let first = state
            .bounds_for_source_offset(source.start, CaretAffinity::Downstream)
            .filter(visible);
        let last = state
            .bounds_for_source_offset(source.end, CaretAffinity::Upstream)
            .filter(visible);
        let (first, last) = (first.or(last)?, last.or(first)?);
        let zoom = window.rem_size() / px(16.);
        let (gap, edge) = (px(GAP * zoom), px(EDGE * zoom));
        let size = self.quoting.bar.get().size;
        let top = viewport.top() + edge;
        let floor = viewport.bottom() - edge;
        if floor - top < size.height {
            return None;
        }
        let below = last.bottom() + gap + size.height <= floor;
        let (x, y) = if below {
            (last.right() - size.width / 2., last.bottom() + gap)
        } else {
            (first.left(), first.top() - gap - size.height)
        };
        let x = x
            .min(viewport.right() - size.width - edge)
            .max(viewport.left() + edge);
        let y = y.min(floor - size.height).max(top);

        let store = &self.model.read(cx).store;
        let buttons = [
            (
                quote,
                Ask::Quote,
                "quote",
                store.tr("selection.quote"),
                &self.quoting.quote,
            ),
            (
                side,
                Ask::Side,
                "message-circle-question-mark",
                store.tr("side.title"),
                &self.quoting.side,
            ),
        ];
        let ring = theme::color(cx, "ring");
        let accent = theme::color(cx, "accent");
        let foreground = theme::color(cx, "foreground");
        let buttons: Vec<AnyElement> = buttons
            .into_iter()
            .filter(|(offered, ..)| *offered)
            .map(|(_, ask, icon, label, focus)| {
                div()
                    .id(icon)
                    .track_focus(focus)
                    .flex()
                    .items_center()
                    .gap(dp(4.))
                    .px(dp(8.))
                    .py(dp(3.))
                    .rounded(dp(6.))
                    .border_1()
                    .border_color(transparent_black())
                    .focus_visible(move |s| s.border_color(ring.opacity(0.7)))
                    .cursor_pointer()
                    .hover(move |s| s.bg(accent))
                    .child(widgets::icon(icon, 14., foreground))
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.take_selection(ask, window, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let (drawn, view) = (self.quoting.bar.clone(), cx.entity());
        let measured = size.width > px(0.);
        let bar = div()
            .id("selection-actions")
            .occlude()
            .flex()
            .items_center()
            .gap(dp(2.))
            .p(dp(2.))
            .rounded(dp(8.))
            .border_1()
            .border_color(theme::color(cx, "border"))
            .bg(theme::color(cx, "popover"))
            .text_color(foreground)
            .text_xs()
            .shadow_md()
            // Its size is known after the first frame; until then it stays out of sight.
            .when(!measured, |d| d.opacity(0.))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .children(buttons)
            .on_prepaint(move |bounds, window, _| {
                if drawn.replace(bounds).size != bounds.size {
                    let view = view.clone();
                    window.on_next_frame(move |_, cx| view.update(cx, |_, cx| cx.notify()));
                }
            })
            .keep_text_selection("selection-actions");
        Some(
            deferred(anchored().position(point(x, y)).snap_to_window().child(bar))
                .with_priority(1)
                .into_any_element(),
        )
    }
}

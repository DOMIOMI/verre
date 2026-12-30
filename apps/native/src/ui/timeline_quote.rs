//! Quoting text selected in an agent answer, with a small bar beside the selection
//! (`apps/web/src/components/chat/SelectionActions.tsx`).

use std::{cell::Cell, rc::Rc};

use gpui_kit::base::{ElementExt as _, TextSelection};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::quote;

use super::timeline::{TimelineEvent, TimelineView};
use super::widgets::{self, dp};
use crate::{model::ModelEvent, theme};

const GAP: f32 = 6.;
const EDGE: f32 = 8.;
/// The height the button back to the latest message takes at the bottom.
const JUMP_BUTTON: f32 = 36.;

#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Quote,
    Side,
}

pub struct Quoting {
    /// Whether the bar was asked for.
    shown: bool,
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
            shown: false,
            visible: false,
            bar: Rc::default(),
            quote: cx.focus_handle().tab_stop(true),
            side: cx.focus_handle().tab_stop(true),
        }
    }
}

impl TimelineView {
    /// The text of the selection as a copy takes it, to seed the find bar; text selected
    /// outside the conversation counts too.
    pub(super) fn selection_text(&self, window: &mut Window, cx: &mut App) -> String {
        match self.selected(cx) {
            Some(copied) => copied.text,
            None => TextSelection::selected_text(window, cx),
        }
    }

    /// The quote of the selection, when it takes in part of an agent answer.
    fn quotable(&self, cx: &App) -> Option<String> {
        let copied = self.selected(cx)?;
        quote::quote_block(&copied.text, copied.answer)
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
        let shown = std::mem::take(&mut self.quoting.shown);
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
        if self.quoting.shown && !self.over_bar(position) {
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
            cx.on_next_frame(window, |this, _, cx| {
                let (quote, side) = this.offers(cx);
                let shown = (quote || side) && this.quotable(cx).is_some();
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
        let block = self.quotable(cx);
        self.hide_quote_bar(cx);
        let Some(block) = block else {
            return false;
        };
        self.clear_selection(cx);
        TextSelection::clear(window, cx);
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

    /// Whether the selection can go into the message box as a quote.
    pub(super) fn can_quote(&self, cx: &App) -> bool {
        self.offers(cx).0 && self.quotable(cx).is_some()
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
        if !self.quoting.shown {
            return None;
        }
        let (quote, side) = self.offers(cx);
        let viewport = self.list.viewport_bounds();
        let visible = |line: &Bounds<Pixels>| {
            line.bottom() > viewport.top() && line.top() < viewport.bottom()
        };
        let (first, last) = self.selection_ends(cx);
        let (first, last) = (first.filter(visible), last.filter(visible));
        let (first, last) = (first.or(last)?, last.or(first)?);
        let zoom = window.rem_size() / px(16.);
        let (gap, edge) = (px(GAP * zoom), px(EDGE * zoom));
        let size = self.quoting.bar.get().size;
        let top = viewport.top() + edge;
        // The button back to the latest message is there while the list is not at its end.
        let button = if self.at_bottom() && !self.detached() {
            0.
        } else {
            JUMP_BUTTON
        };
        let floor = viewport.bottom() - edge - px(button * zoom);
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

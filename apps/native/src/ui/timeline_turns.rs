//! The turn rail in the left gutter and the previous and next turn steps
//! (`apps/web/src/components/chat/TurnRail.tsx`).

use std::{cell::Cell, rc::Rc};

use gpui_kit::base::ElementExt as _;
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    keyboard::Command,
    turns::{self, TurnView},
};
use verre_proto::rpc::{ThreadTurn, ThreadTurnsResult};

use super::timeline::TimelineView;
use super::timeline_scroll::Toward;
use super::widgets::{self, dp};
use super::{keys, rows};
use crate::theme;

/// Free space the rail needs left of the conversation text, in design pixels.
const GUTTER: f32 = 48.;
const STRIP_LEFT: f32 = 16.;
const STRIP_WIDTH: f32 = 24.;
const SPACING: f32 = 8.;
/// How far below the top edge a jumped-to prompt lands.
const TARGET_OFFSET: f32 = 24.;

/// The first and last rows in view, the viewport's size and whether older history remains.
pub type Seen = (Option<(usize, usize)>, Size<Pixels>, bool, bool);

pub struct Turns {
    pub list: Rc<Vec<ThreadTurn>>,
    /// The core's directory of turns before the loaded items.
    older: Vec<ThreadTurn>,
    /// The first loaded item the directory was read for.
    older_for: Option<String>,
    hover: Option<usize>,
    pub focus: FocusHandle,
    /// Where the strips were last drawn.
    strips: Rc<Cell<Bounds<Pixels>>>,
    /// The rows in view and the viewport at the last render, to render again when they change.
    pub drawn: Rc<Cell<Seen>>,
}

impl Turns {
    pub fn new(cx: &mut App) -> Self {
        Self {
            list: Rc::default(),
            older: Vec::new(),
            older_for: None,
            hover: None,
            focus: cx.focus_handle().tab_stop(true),
            strips: Rc::default(),
            drawn: Rc::default(),
        }
    }
}

impl TimelineView {
    pub(super) fn refresh_turns(&mut self, cx: &mut Context<Self>) {
        if !self.primary {
            return;
        }
        let Some(thread) = self.thread(self.model.read(cx)) else {
            self.turns.list = Rc::default();
            return;
        };
        let first = thread
            .items
            .first()
            .filter(|_| thread.has_more)
            .map(|item| item.id.clone());
        self.turns.list = Rc::new(turns::thread_turns(&self.turns.older, &thread.items));
        if first == self.turns.older_for {
            return;
        }
        self.turns.older_for = first.clone();
        if first.is_none() {
            self.turns.older.clear();
            self.refresh_turns(cx);
            return;
        }
        let params = serde_json::json!({ "threadId": self.thread_id });
        let receiver = self.model.update(cx, |model, cx| {
            model.ask::<ThreadTurnsResult>(cx, "threads.turns", params)
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(result)) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.turns.older_for != first {
                    return;
                }
                this.turns.older = result.turns;
                if let Some(thread) = this.thread(this.model.read(cx)) {
                    this.turns.list =
                        Rc::new(turns::thread_turns(&this.turns.older, &thread.items));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn turn_view(&self, cx: &App) -> Option<TurnView> {
        let (first, last) = self.visible_rows()?;
        turns::turn_view(
            &self.turns.list,
            self.row_ordinal(first, cx)?,
            self.row_ordinal(last, cx)?,
        )
    }

    /// Whether the latest item is in view.
    fn at_end(&self, cx: &App) -> bool {
        let detached = self
            .thread(self.model.read(cx))
            .is_some_and(|thread| thread.history.is_some());
        !detached
            && (self.list.is_following_tail() || self.list.is_scrolled_to_end().unwrap_or(true))
    }

    pub(super) fn blur_rail(&mut self, cx: &mut Context<Self>) {
        if self.turns.hover.take().is_some() {
            cx.notify();
        }
    }

    /// Moves to the previous (-1) or next (1) turn.
    pub(super) fn step_turn(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let turns = self.turns.list.clone();
        let target =
            turns::step_target(&turns, self.turn_view(cx), delta, self.at_end(cx)).cloned();
        if let Some(turn) = target {
            self.reveal_turn(turn, window, cx);
        }
    }

    /// Lands the turn's prompt near the top, returning to following when that is the end.
    fn reveal_turn(&mut self, turn: ThreadTurn, window: &mut Window, cx: &mut Context<Self>) {
        self.jump(turn.ordinal, window, cx, move |this, window, cx| {
            let Some((row, _)) = this.row_of(&turn.item_id, cx) else {
                return;
            };
            this.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
            cx.notify();
            let seq = this.jumps.get();
            // The rows above are measured once the list has drawn this one.
            cx.on_next_frame(window, move |_, window, cx| {
                cx.on_next_frame(window, move |this, window, cx| {
                    if this.jumps.get() != seq || this.list.is_following_tail() {
                        return;
                    }
                    let zoom = window.rem_size() / px(16.);
                    this.list.scroll_by(px(-TARGET_OFFSET * zoom));
                    cx.notify();
                });
                cx.notify();
            });
        });
    }

    pub(super) fn turn_rail(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let turns = self.turns.list.clone();
        let count = turns.len();
        if !self.primary || count < 2 {
            return None;
        }
        let viewport = self.list.viewport_bounds().size;
        let zoom = window.rem_size() / px(16.);
        let width = viewport.width / px(zoom);
        let inner = width - 40.;
        let column =
            rows::column_width(self.model.read(cx)).map_or(inner, |column| column.min(inner));
        if (width - column) / 2. < GUTTER {
            return None;
        }
        let tall = viewport.height / px(zoom);
        let height = ((count - 1) as f32 * SPACING).min((tall - 236.).max(64.));
        let top = (tall - height) / 2.;
        let view = self.turn_view(cx);
        let at_end = self.at_end(cx);
        let focused = self.turns.focus.is_focused(window);
        let current = view
            .and_then(|view| usize::try_from(view.current).ok())
            .filter(|&current| current < count);
        let hover = self
            .turns
            .hover
            .filter(|&hover| hover < count)
            .or_else(|| focused.then(|| current.unwrap_or(0)));
        let shown = view.and_then(|view| view.shown);
        let previous = turns::step_target(&turns, view, -1, at_end).cloned();
        let next = turns::step_target(&turns, view, 1, at_end).cloned();

        let foreground = theme::color(cx, "foreground");
        let muted = theme::color(cx, "mutedForeground");
        let strips = self.turns.strips.clone();
        let stride = turns::strip_stride(count, height);
        let paint = canvas(
            move |bounds, _, _| strips.set(bounds),
            move |bounds, _, window, _| {
                // Where strips stand for several turns, a slider shows what is in view.
                if let Some((first, last)) = shown.filter(|_| stride > 1) {
                    let at =
                        |index: usize| bounds.size.height * (index as f32 / (count - 1) as f32);
                    let end = px(4. * zoom);
                    let slider = Bounds::new(
                        point(bounds.left(), bounds.top() + at(first) - end),
                        size(bounds.size.width / 2., at(last) - at(first) + end * 2.),
                    );
                    window.paint_quad(
                        fill(slider, foreground.opacity(0.5)).corner_radii(px(4. * zoom)),
                    );
                }
                for index in (0..count).filter(|at| at % stride == 0 || hover == Some(*at)) {
                    let distance = hover.map(|hover| hover.abs_diff(index).div_ceil(stride));
                    let color = if distance == Some(0) {
                        foreground.opacity(0.7)
                    } else if shown.is_some_and(|(a, b)| (a..=b).contains(&index)) {
                        foreground.opacity(0.5)
                    } else {
                        muted.opacity(0.25)
                    };
                    let y = bounds.size.height * (index as f32 / (count - 1) as f32);
                    let strip = Bounds::new(
                        point(bounds.left(), bounds.top() + y - px(zoom)),
                        size(
                            bounds.size.width * turns::strip_scale(distance),
                            px(2. * zoom),
                        ),
                    );
                    window.paint_quad(fill(strip, color).corner_radii(px(zoom)));
                }
            },
        )
        .absolute()
        .top(dp(4.))
        .left_0()
        .w_full()
        .h(dp(height));

        let ring = theme::color(cx, "ring");
        let area = div()
            .id("turn-rail")
            .role(Role::Group)
            .aria_label(self.model.read(cx).store.tr("thread.turns"))
            .track_focus(&self.turns.focus)
            .absolute()
            .left(dp(STRIP_LEFT))
            .top(dp(top - 4.))
            .w(dp(STRIP_WIDTH))
            .h(dp(height + 8.))
            .cursor_pointer()
            .block_mouse_except_scroll()
            .rounded(dp(4.))
            .focus_visible(move |s| s.border_1().border_color(ring.opacity(0.7)))
            .child(paint)
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button.is_some() {
                    return;
                }
                let index = this.turn_at(event.position);
                if this.turns.hover != index {
                    this.turns.hover = index;
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                if !inside && this.turns.hover.take().is_some() {
                    cx.notify();
                }
            }))
            // Pressing takes neither focus nor the text selection.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                // Enter and Space are handled as keys, which know the previewed turn.
                if matches!(event, ClickEvent::Keyboard(_)) {
                    return;
                }
                let turn = this
                    .turn_at(event.position())
                    .and_then(|index| this.turns.list.get(index).cloned());
                if let Some(turn) = turn {
                    this.turns.hover = None;
                    this.reveal_turn(turn, window, cx);
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let at = hover.unwrap_or(0);
                let next = match event.keystroke.key.as_str() {
                    "up" => at.saturating_sub(1),
                    "down" => (at + 1).min(count - 1),
                    "home" => 0,
                    "end" => count - 1,
                    "enter" | "space" => {
                        cx.stop_propagation();
                        if let Some(turn) = this.turns.list.get(at).cloned() {
                            this.reveal_turn(turn, window, cx);
                        }
                        return;
                    }
                    _ => return,
                };
                cx.stop_propagation();
                this.turns.hover = Some(next);
                cx.notify();
            }));

        let model = self.model.read(cx);
        let store = &model.store;
        let previous_label =
            keys::hint(model, store.tr("keys.previousTurn"), Command::PreviousTurn);
        let next_label = keys::hint(model, store.tr("keys.nextTurn"), Command::NextTurn);
        let no_text = store.tr("thread.turnNoText");
        let step = |id: &'static str,
                    icon: &str,
                    label: String,
                    at: f32,
                    target: Option<ThreadTurn>,
                    cx: &mut Context<Self>| {
            let button = widgets::icon_button_xs(id, icon, label, cx)
                .disabled(target.is_none())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(turn) = target.clone() {
                        this.reveal_turn(turn, window, cx);
                    }
                }));
            div()
                .absolute()
                .left(dp(STRIP_LEFT))
                .top(dp(at))
                .w(dp(STRIP_WIDTH))
                .flex()
                .justify_center()
                .block_mouse_except_scroll()
                .opacity(0.)
                .hover(|s| s.opacity(1.))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .child(button)
        };
        let up = step(
            "turn-previous",
            "chevron-up",
            previous_label,
            top - 30.,
            previous,
            cx,
        );
        let down = step(
            "turn-next",
            "chevron-down",
            next_label,
            top + height + 6.,
            next,
            cx,
        );

        let card = hover.and_then(|index| {
            let turn = turns.get(index)?;
            let area = self.turns.strips.get();
            if area.size.height == px(0.) {
                return None;
            }
            let y = area.top() + area.size.height * (index as f32 / (count - 1) as f32);
            let prompt = if turn.prompt.is_empty() {
                no_text.to_owned()
            } else {
                turn.prompt.clone()
            };
            let card = div()
                .w(dp(320.))
                .p(dp(12.))
                .rounded(dp(12.))
                .border_1()
                .border_color(theme::color(cx, "border"))
                .bg(theme::color(cx, "popover"))
                .shadow_lg()
                .text_sm()
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(prompt),
                )
                .when_some(turn.reply.clone(), |d, reply| {
                    d.child(
                        div()
                            .mt(dp(4.))
                            .line_clamp(3)
                            .text_ellipsis()
                            .text_color(muted)
                            .child(reply),
                    )
                })
                .child(
                    div()
                        .mt(dp(6.))
                        .text_xs()
                        .text_color(muted.opacity(0.7))
                        .child(format!("{} / {count}", index + 1)),
                );
            Some(
                deferred(
                    anchored()
                        .anchor(Anchor::LeftCenter)
                        .position(point(area.left() + px(32. * zoom), y))
                        .snap_to_window()
                        .child(card),
                )
                .with_priority(1),
            )
        });

        Some(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .w(dp(GUTTER))
                .child(area)
                .child(up)
                .child(down)
                .children(card)
                .keep_text_selection("turn-rail")
                .into_any_element(),
        )
    }

    /// The turn a pointer position over the rail points at.
    fn turn_at(&self, position: Point<Pixels>) -> Option<usize> {
        let area = self.turns.strips.get();
        if area.size.height <= px(0.) {
            return None;
        }
        let ratio = (position.y - area.top()) / area.size.height;
        Some(turns::index_at(ratio, self.turns.list.len()))
    }

    /// Renders again once the list has laid out rows other than those last drawn.
    pub(super) fn watch_layout(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (view, drawn) = (cx.entity(), self.turns.drawn.clone());
        canvas(
            move |_, window, cx| {
                let this = view.read(cx);
                let seen = (
                    this.visible_rows(),
                    this.list.viewport_bounds().size,
                    this.scroll.has_older,
                    this.scroll.upward.get(),
                );
                if drawn.replace(seen) != seen {
                    let page = this.wants_page(cx);
                    let view = view.clone();
                    window.on_next_frame(move |_, cx| {
                        view.update(cx, |this, cx| {
                            match page {
                                Some(Toward::Older) => this.load_older(false, cx),
                                Some(Toward::Newer) => this.load_newer(cx),
                                None => this.prefill(cx),
                            }
                            cx.notify();
                        })
                    });
                }
                view.update(cx, |this, cx| this.remember(cx));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
    }
}

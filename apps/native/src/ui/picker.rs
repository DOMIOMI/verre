//! The list a setting opens (`OptionPicker.tsx`): a short menu with descriptions and a reset
//! row, or a searchable list above twelve choices.

use std::rc::Rc;

use gpui_kit::base::input::{Enter, MoveDown, MoveUp};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::composer::{Choice, SEARCHABLE_AFTER, choice_matches, reset_value};

use super::{widgets, widgets::dp};
use crate::theme;

pub type Pick = Rc<dyn Fn(&str, &mut Window, &mut App)>;

pub struct Labels {
    pub title: String,
    pub empty: String,
    pub reset: String,
}

pub struct Picker {
    labels: Labels,
    /// Ordered by group.
    list: Vec<Choice>,
    current: String,
    reset: Option<String>,
    search: Option<Entity<InputState>>,
    pub focus: FocusHandle,
    /// Index into the shown choices; the reset row follows them.
    active: usize,
    scroll: ScrollHandle,
    revealed: bool,
    pick: Pick,
    _subscriptions: Vec<Subscription>,
}

/// Groups keep the order the agent first names them.
fn grouped(list: Vec<Choice>) -> Vec<Choice> {
    let mut sections: Vec<(String, Vec<Choice>)> = Vec::new();
    for choice in list {
        match sections.iter_mut().find(|(s, _)| *s == choice.section) {
            Some((_, rows)) => rows.push(choice),
            None => sections.push((choice.section.clone(), vec![choice])),
        }
    }
    sections.into_iter().flat_map(|(_, rows)| rows).collect()
}

impl Picker {
    pub fn new(
        labels: Labels,
        list: Vec<Choice>,
        current: String,
        default: Option<String>,
        pick: Pick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let searchable = list.len() > SEARCHABLE_AFTER;
        let reset = (!searchable)
            .then(|| reset_value(&list, &current, default.as_deref()).map(str::to_owned))
            .flatten();
        let list = grouped(list);
        let active = list.iter().position(|c| c.value == current).unwrap_or(0);
        let mut subscriptions = Vec::new();
        let search = searchable.then(|| {
            let title = format!("{}…", labels.title);
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(title));
            subscriptions.push(cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.active = 0;
                    this.scroll.set_offset(point(px(0.), px(0.)));
                    cx.notify();
                }
            }));
            input
        });
        let focus = match &search {
            Some(input) => input.focus_handle(cx),
            None => cx.focus_handle(),
        };
        Self {
            labels,
            list,
            current,
            reset,
            search,
            focus,
            active,
            scroll: ScrollHandle::new(),
            revealed: false,
            pick,
            _subscriptions: subscriptions,
        }
    }

    fn shown(&self, cx: &App) -> Vec<Choice> {
        let query = self
            .search
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        self.list
            .iter()
            .filter(|c| choice_matches(c, &c.label, &query))
            .cloned()
            .collect()
    }

    /// The row of the list that holds a choice, counting headings.
    fn child_of(shown: &[Choice], index: usize, title: bool) -> usize {
        let mut child = usize::from(title);
        let mut section = None;
        for (at, choice) in shown.iter().enumerate() {
            if section != Some(&choice.section) {
                section = Some(&choice.section);
                child += usize::from(!choice.section.is_empty());
            }
            if at == index {
                break;
            }
            child += 1;
        }
        child
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        let len = (shown.len() + usize::from(self.reset.is_some())) as isize;
        if len == 0 {
            return;
        }
        self.active = (self.active as isize + delta).rem_euclid(len) as usize;
        self.scroll
            .scroll_to_item(Self::child_of(&shown, self.active, self.search.is_none()));
        cx.notify();
    }

    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        let value = match shown.get(index) {
            Some(choice) => choice.value.clone(),
            None => match &self.reset {
                Some(reset) if index == shown.len() => reset.clone(),
                _ => return,
            },
        };
        let pick = self.pick.clone();
        window.defer(cx, move |window, cx| pick(&value, window, cx));
    }

    /// A long list opens with the current choice in the middle.
    fn reveal(&mut self, shown: &[Choice], window: &mut Window, cx: &mut Context<Self>) {
        if self.revealed {
            return;
        }
        let child = Self::child_of(shown, self.active, self.search.is_none());
        let Some(item) = self.scroll.bounds_for_item(child) else {
            window.request_animation_frame();
            return;
        };
        self.revealed = true;
        let view = self.scroll.bounds();
        let offset = self.scroll.offset();
        let y = (offset.y + view.center().y - item.center().y)
            .max(-self.scroll.max_offset().y)
            .min(px(0.));
        self.scroll.set_offset(point(offset.x, y));
        cx.notify();
    }

    fn row(&self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(("choice", index))
            .flex()
            .items_start()
            .gap(dp(8.))
            // A list too long for its box scrolls instead of pressing its rows together.
            .flex_none()
            .min_h(dp(28.))
            .px(dp(8.))
            .py(dp(4.))
            .rounded(dp(6.))
            .cursor_pointer()
            .when(index == self.active, |d| d.bg(theme::color(cx, "accent")))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.active != index {
                    this.active = index;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.choose(index, window, cx)))
    }
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown(cx);
        self.reveal(&shown, window, cx);
        let muted = theme::color(cx, "mutedForeground");
        let warning = theme::color(cx, "warningForeground");
        let foreground = theme::color(cx, "foreground");
        let searchable = self.search.is_some();
        let heading = |text: String| {
            div()
                .px(dp(8.))
                .pt(dp(6.))
                .pb(dp(2.))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted)
                .child(text)
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if !searchable {
            rows.push(heading(self.labels.title.clone()).into_any_element());
        }
        let mut section: Option<String> = None;
        for (index, choice) in shown.iter().enumerate() {
            if section.as_deref() != Some(choice.section.as_str()) {
                section = Some(choice.section.clone());
                if !choice.section.is_empty() {
                    rows.push(heading(choice.section.to_uppercase()).into_any_element());
                }
            }
            let checked = choice.value == self.current;
            let label = div()
                .min_w_0()
                .line_clamp(2)
                .text_ellipsis()
                .child(choice.label.clone());
            let long = choice.label.chars().count() > 48;
            let spoken = match &choice.description {
                Some(more) if !more.is_empty() => format!("{}. {more}", choice.label),
                _ => choice.label.to_string(),
            };
            let row = self
                .row(index, cx)
                .role(Role::ListBoxOption)
                .aria_label(spoken)
                .aria_selected(checked)
                .when(choice.danger, |d| {
                    d.child(
                        div()
                            .pt(dp(3.))
                            .child(widgets::icon("shield-off", 14., warning)),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(label)
                        .when_some(
                            choice.description.clone().filter(|_| !searchable),
                            |d, text| d.child(div().text_xs().text_color(muted).child(text)),
                        ),
                )
                .when(checked, |d| {
                    d.child(
                        div()
                            .pt(dp(3.))
                            .child(widgets::icon("check", 14., foreground)),
                    )
                });
            let row = if long {
                widgets::with_tooltip(row, choice.label.clone())
            } else {
                row
            };
            rows.push(row.into_any_element());
        }
        if shown.is_empty() {
            rows.push(
                div()
                    .px(dp(8.))
                    .py(dp(6.))
                    .text_color(muted)
                    .child(self.labels.empty.clone())
                    .into_any_element(),
            );
        }
        if self.reset.is_some() {
            rows.push(
                self.row(shown.len(), cx)
                    .role(Role::Button)
                    .aria_label(self.labels.reset.clone())
                    .mt(dp(4.))
                    .items_center()
                    .border_t_1()
                    .border_color(theme::color(cx, "border"))
                    .child(widgets::icon("rotate-ccw", 14., muted))
                    .child(self.labels.reset.clone())
                    .into_any_element(),
            );
        }
        div()
            .id("picker")
            .flex()
            .flex_col()
            .text_sm()
            .text_color(foreground)
            .w(dp(if searchable { 320. } else { 288. }))
            .map(|d| match &self.search {
                None => d.track_focus(&self.focus).on_key_down(cx.listener(
                    |this, event: &KeyDownEvent, window, cx| {
                        match event.keystroke.key.as_str() {
                            "up" => this.step(-1, cx),
                            "down" | "tab" => this.step(1, cx),
                            "enter" | "space" => this.choose(this.active, window, cx),
                            _ => return,
                        }
                        cx.stop_propagation();
                    },
                )),
                Some(input) => d
                    .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                        this.step(-1, cx);
                        cx.stop_propagation();
                    }))
                    .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                        this.step(1, cx);
                        cx.stop_propagation();
                    }))
                    .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                        this.choose(this.active, window, cx);
                        cx.stop_propagation();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(dp(8.))
                            .px(dp(10.))
                            .border_b_1()
                            .border_color(theme::color(cx, "border"))
                            .child(widgets::icon("search", 14., muted))
                            .child(Input::new(input).appearance(false).bordered(false)),
                    ),
            })
            .child(
                div()
                    .id("picker-list")
                    .flex()
                    .flex_col()
                    .max_h(dp(352.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p(dp(4.))
                    .children(rows),
            )
    }
}

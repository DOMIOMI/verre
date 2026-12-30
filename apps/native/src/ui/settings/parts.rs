//! The rows and controls settings pages are built from.

use std::rc::Rc;

use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::Button,
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::SettingsView;
use crate::{
    theme,
    ui::{
        widgets,
        widgets::{RowTitle, dp},
    },
};

/// Headings and notes outside a card line up with the card's row text, as on the web.
pub fn section_title(title: impl Into<SharedString>, action: Option<AnyElement>) -> Div {
    div()
        .mb(dp(10.))
        .min_h(dp(28.))
        .px(dp(16.))
        .flex()
        .items_center()
        .justify_between()
        .gap(dp(12.))
        .child(
            div()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .children(action)
}

pub fn subtitle(text: impl Into<SharedString>, first: bool, cx: &App) -> Div {
    div()
        .mb(dp(8.))
        .px(dp(16.))
        .when(!first, |d| d.mt(dp(24.)))
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::color(cx, "mutedForeground"))
        .child(text.into())
}

pub fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .mt(dp(16.))
        .mb(dp(8.))
        .px(dp(16.))
        .text_xs()
        .text_color(theme::color(cx, "mutedForeground"))
        .child(text.into())
}

/// The frame of a settings card.
pub fn card_surface(cx: &App) -> Div {
    let card = theme::color(cx, "card").opacity(0.4);
    div()
        .rounded(dp(12.))
        .border_1()
        .border_color(theme::color(cx, "border").opacity(0.6))
        .bg(widgets::over_background(card, cx))
        .shadow_xs()
}

/// Rows in one bordered card, divided by hairlines.
pub fn group(rows: Vec<AnyElement>, cx: &App) -> Div {
    let border = theme::color(cx, "border");
    card_surface(cx)
        .flex()
        .flex_col()
        .overflow_hidden()
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            div()
                .when(index > 0, |d| {
                    d.border_t_1().border_color(border.opacity(0.5))
                })
                .child(row)
        }))
}

/// A label and hint with a control beside them; the control wraps below when space runs out.
pub fn row(
    label: impl RowTitle,
    hint: Option<SharedString>,
    control: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let name = label.name();
    let described = hint.clone();
    let hint = hint.map(|hint| div().child(hint).into_any_element());
    let row = rich_row(label, hint, control, cx);
    let Some(name) = name else {
        return row;
    };
    // The title and hint are plain text with no node; the group around the control says them.
    div()
        .id(ElementId::Name(name.clone()))
        .role(Role::Group)
        .aria_label(name)
        .when_some(described, |d, hint| d.aria_description(hint))
        .child(row)
        .into_any_element()
}

/// `row` with a hint of more than one piece of text.
pub fn rich_row(
    label: impl IntoElement,
    hint: Option<AnyElement>,
    control: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(dp(32.))
        .gap_y(dp(12.))
        .px(dp(16.))
        .py(dp(12.))
        .child(
            div()
                .flex_1()
                .min_w(dp(240.))
                .flex()
                .flex_col()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label))
                .when_some(hint, |d, hint| {
                    d.child(
                        div()
                            .mt(dp(2.))
                            .text_xs()
                            .text_color(theme::color(cx, "mutedForeground"))
                            .child(hint),
                    )
                }),
        )
        .children(control.map(|control| {
            div()
                .flex()
                .items_center()
                .gap(dp(8.))
                .ml_auto()
                .child(control)
        }))
        .into_any_element()
}

pub fn switch(
    id: &'static str,
    label: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    on_change: impl Fn(&mut SettingsView, bool, &mut Context<SettingsView>) + 'static,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    Switch::new(id)
        .checked(checked)
        .accessibility_label(label.into())
        .disabled(disabled)
        .on_click(cx.listener(move |this, checked: &bool, _, cx| on_change(this, *checked, cx)))
        .into_any_element()
}

/// One choice of a segmented control, optionally with an icon.
pub struct Segment {
    value: &'static str,
    label: SharedString,
    icon: Option<&'static str>,
}

impl From<(&'static str, SharedString)> for Segment {
    fn from((value, label): (&'static str, SharedString)) -> Self {
        Self {
            value,
            label,
            icon: None,
        }
    }
}

impl From<(&'static str, SharedString, &'static str)> for Segment {
    fn from((value, label, icon): (&'static str, SharedString, &'static str)) -> Self {
        Self {
            value,
            label,
            icon: Some(icon),
        }
    }
}

/// Mutually exclusive choices shown side by side.
pub fn segmented<S: Into<Segment>>(
    id: &'static str,
    options: Vec<S>,
    selected: &str,
    on_select: impl Fn(&mut SettingsView, &'static str, &mut Window, &mut Context<SettingsView>)
    + 'static,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    segments(id, options, selected, false, false, on_select, cx)
}

/// `segmented` over the whole width, in equal parts.
pub fn segmented_wide<S: Into<Segment>>(
    id: &'static str,
    options: Vec<S>,
    selected: &str,
    on_select: impl Fn(&mut SettingsView, &'static str, &mut Window, &mut Context<SettingsView>)
    + 'static,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    segments(id, options, selected, false, true, on_select, cx)
}

pub fn segmented_disabled<S: Into<Segment>>(
    id: &'static str,
    options: Vec<S>,
    selected: &str,
    disabled: bool,
    on_select: impl Fn(&mut SettingsView, &'static str, &mut Window, &mut Context<SettingsView>)
    + 'static,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    segments(id, options, selected, disabled, false, on_select, cx)
}

fn segments<S: Into<Segment>>(
    id: &'static str,
    options: Vec<S>,
    selected: &str,
    disabled: bool,
    wide: bool,
    on_select: impl Fn(&mut SettingsView, &'static str, &mut Window, &mut Context<SettingsView>)
    + 'static,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let on_select = Rc::new(on_select);
    let muted = theme::color(cx, "muted");
    let surface = theme::color(cx, "background");
    let foreground = theme::color(cx, "foreground");
    let quiet = theme::color(cx, "mutedForeground");
    div()
        .flex()
        .flex_wrap()
        .gap(dp(2.))
        .p(dp(2.))
        .rounded(dp(8.))
        .bg(muted)
        .when(disabled, |d| d.opacity(0.5))
        .children(options.into_iter().map(|option| {
            let Segment { value, label, icon } = option.into();
            let current = value == selected;
            let on_select = on_select.clone();
            div()
                .id(ElementId::Name(format!("{id}:{value}").into()))
                .role(Role::RadioButton)
                .aria_label(label.clone())
                .aria_toggled(current.into())
                .h(dp(24.))
                .px(dp(10.))
                .flex()
                .when(wide, |d| d.flex_1().justify_center())
                .items_center()
                .rounded(dp(6.))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .when(!disabled, |d| d.cursor_pointer())
                .text_color(if current { foreground } else { quiet })
                .gap(dp(6.))
                .when(current, |d| d.bg(surface).shadow_xs())
                .children(
                    icon.map(|icon| {
                        widgets::icon(icon, 14., if current { foreground } else { quiet })
                    }),
                )
                .child(label)
                .when(!disabled, |d| {
                    d.tab_index(0).focus_visible(|s| s.bg(surface)).on_click(
                        cx.listener(move |this, _, window, cx| on_select(this, value, window, cx)),
                    )
                })
        }))
        .into_any_element()
}

/// A button naming the current choice that opens the others.
#[allow(clippy::too_many_arguments)]
pub fn select(
    id: &'static str,
    current: impl Into<SharedString>,
    options: Vec<(String, SharedString)>,
    selected: String,
    disabled: bool,
    on_select: impl Fn(&mut SettingsView, &str, &mut Window, &mut Context<SettingsView>) + 'static,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let view = cx.weak_entity();
    let on_select = Rc::new(on_select);
    let current = current.into();
    Button::new(id)
        .accessibility_label(current.clone())
        .on_click(|_, _, _| {})
        .outline()
        .small()
        .disabled(disabled)
        .child(
            div()
                .min_w(dp(104.))
                .flex()
                .items_center()
                .justify_between()
                .gap(dp(8.))
                .child(div().truncate().child(current))
                .child(widgets::icon(
                    "chevron-down",
                    14.,
                    theme::color(cx, "mutedForeground"),
                )),
        )
        .dropdown_menu(move |mut menu, _, _| {
            menu = menu.min_w(px(176.)).scrollable(true).max_h(px(420.));
            for (value, label) in &options {
                let (view, on_select, value) = (view.clone(), on_select.clone(), value.clone());
                menu = menu.item(
                    PopupMenuItem::new(label.clone())
                        .checked(value == selected)
                        .on_click(move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| on_select(this, &value, window, cx));
                        }),
                );
            }
            menu
        })
        .into_any_element()
}

/// What a badge says about its subject, as the web's badge variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Info,
    Success,
    Warning,
    Error,
    Secondary,
    Outline,
}

pub fn badge(tone: Tone, cx: &App) -> Div {
    let tinted = |role: &str, text: &str| {
        let strength = if theme::is_dark(cx) { 0.16 } else { 0.08 };
        (
            theme::color(cx, role).opacity(strength),
            theme::color(cx, text),
        )
    };
    let (background, text) = match tone {
        Tone::Info => tinted("info", "infoForeground"),
        Tone::Success => tinted("success", "successForeground"),
        Tone::Warning => tinted("warning", "warningForeground"),
        Tone::Error => tinted("error", "errorForeground"),
        Tone::Secondary => tinted("foreground", "secondaryForeground"),
        Tone::Outline => (transparent_black(), theme::color(cx, "mutedForeground")),
    };
    let border = match tone {
        Tone::Outline => theme::color(cx, "border"),
        _ => transparent_black(),
    };
    div()
        .flex_none()
        .h(dp(18.))
        .flex()
        .items_center()
        .gap(dp(4.))
        .px(dp(6.))
        .rounded(dp(4.))
        .border_1()
        .border_color(border)
        .bg(background)
        .text_size(rems(11. / 16.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(text)
}

/// A key or chord, as printed on the keyboard.
pub fn kbd(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .h(dp(20.))
        .min_w(dp(20.))
        .flex()
        .items_center()
        .justify_center()
        .px(dp(6.))
        .rounded(dp(4.))
        .bg(theme::color(cx, "foreground").opacity(0.07))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::color(cx, "mutedForeground"))
        .child(text.into())
        .into_any_element()
}

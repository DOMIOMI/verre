//! What a window without a system title bar needs: draggable headers, caption buttons and the
//! room that keeps controls clear of them.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{keyboard::Command, store::Pane};

use super::{actions as app_actions, hosts, keys, widgets};
use crate::{model::Model, theme};

pub const TOPBAR: f32 = 48.;
const CAPTION_WIDTH: f32 = 46.;

#[derive(Clone, Copy, PartialEq)]
pub enum Slot {
    Main,
    Drawer,
}

/// Verre draws the caption buttons on Windows; macOS keeps its traffic lights and Linux its
/// system title bar.
fn custom_caption() -> bool {
    cfg!(target_os = "windows")
}

pub fn drawer_shown(model: &Model) -> bool {
    model.store.route.thread().is_some() && model.store.right_drawer.is_some()
}

/// Room a header keeps at its end for the caption buttons.
pub fn end_inset(slot: Slot, model: &Model) -> f32 {
    if !custom_caption() || (slot == Slot::Main && drawer_shown(model) && !model.drawer_covers) {
        return 0.;
    }
    CAPTION_WIDTH * 3. + 14.
}

/// Room a main header keeps at its start for the traffic lights.
pub fn start_inset(model: &Model, window: &Window) -> f32 {
    let hidden = model.store.ui.sidebar_collapsed || model.narrow;
    if cfg!(target_os = "macos") && hidden && !window.is_fullscreen() {
        90. / model.store.ui.ui_zoom as f32
    } else {
        0.
    }
}

/// Room the header of a page keeps at its start and end. Of two panes the left one is next to the
/// traffic lights and the right one to the caption buttons.
pub fn insets(model: &Model, pane: Option<Pane>, window: &Window) -> (f32, f32) {
    let right = pane.map(|pane| pane.right);
    (
        if right == Some(true) {
            0.
        } else {
            start_inset(model, window)
        },
        if right == Some(false) {
            0.
        } else {
            end_inset(Slot::Main, model)
        },
    )
}

/// The sidebar's button, except in the right one of two panes.
pub fn pane_start(model: &Entity<Model>, pane: Option<Pane>, cx: &App) -> Option<Div> {
    expand_button(model, cx).filter(|_| pane.is_none_or(|pane| !pane.right))
}

/// Closes one of two panes.
pub fn close_pane(model: &Entity<Model>, pane: Pane, cx: &App) -> Div {
    let label = model.read(cx).store.tr("native.closePane");
    let model = model.clone();
    div()
        .occlude()
        .flex_none()
        .child(
            widgets::icon_button("close-pane", "x", label, cx).on_click(move |_, _, cx| {
                model.update(cx, |model, cx| {
                    model.act(cx, |store| store.close_pane(pane.right))
                })
            }),
        )
}

/// Lets the empty parts of a header move the window. Controls inside it must occlude it.
pub fn drag_region(element: Div) -> Div {
    element.window_control_area(WindowControlArea::Drag).when(
        cfg!(target_os = "macos"),
        |element| {
            element.on_mouse_down(MouseButton::Left, |event, window, _| {
                if window.default_prevented() {
                    return;
                }
                if event.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
        },
    )
}

/// Brings a collapsed sidebar back and names another host; part of every main header.
pub fn expand_button(model: &Entity<Model>, cx: &App) -> Option<Div> {
    let state = model.read(cx);
    let (store, narrow) = (&state.store, state.narrow);
    if !narrow && !store.ui.sidebar_collapsed {
        return None;
    }
    let (key, icon) = if narrow {
        ("sidebar.toggle", "panel-left")
    } else {
        ("sidebar.expand", "panel-left-open")
    };
    let (waiting, dot) = store.hidden_attention();
    let label = keys::hint(state, store.tr(key), Command::Sidebar);
    let spoken = match waiting {
        0 => None,
        n => Some(store.trv("sidebar.waiting", &[("n", &n.to_string())])),
    }
    .map(|waiting| format!("{}, {waiting}", store.tr(key)));
    let dot = dot.map(|color| {
        div()
            .absolute()
            .top(widgets::dp(3.))
            .right(widgets::dp(3.))
            .size(widgets::dp(8.))
            .rounded_full()
            .bg(theme::color(cx, color))
    });
    let tag = hosts::tag(store, cx);
    let model = model.clone();
    Some(
        div()
            .occlude()
            .flex_none()
            .flex()
            .items_center()
            .gap(widgets::dp(8.))
            .child(
                div()
                    .relative()
                    .child(
                        widgets::icon_button("expand-sidebar", icon, label, cx)
                            .when_some(spoken, |button, spoken| button.accessibility_label(spoken))
                            .on_click(move |_, _, cx| app_actions::toggle_sidebar(&model, cx)),
                    )
                    .children(dot),
            )
            .children(tag),
    )
}

fn caption(area: WindowControlArea, icon: &str, label: &'static str, cx: &App) -> Stateful<Div> {
    let close = area == WindowControlArea::Close;
    let foreground = theme::color(cx, "foreground");
    let hover = if close {
        rgb(0xe81123).into()
    } else {
        foreground.opacity(0.08)
    };
    let active = if close {
        rgb(0xf1707a).into()
    } else {
        foreground.opacity(0.12)
    };
    let glyph: AnyElement = svg()
        .path(SharedString::from(format!("icons/{icon}.svg")))
        .size(widgets::dp(12.))
        .text_color(foreground.opacity(0.8))
        .into_any_element();
    div()
        .id(SharedString::from(icon.to_owned()))
        .window_control_area(area)
        .role(Role::Button)
        .aria_label(label)
        .occlude()
        .w(widgets::dp(CAPTION_WIDTH))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(active))
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        .child(glyph)
}

/// Minimize, maximize and close, drawn over the top right corner. Windows hit-tests them itself,
/// so snap layouts and the close confirmation behave as on any window.
pub fn caption_buttons(model: &Model, window: &Window, cx: &App) -> Option<Div> {
    if !custom_caption() || window.is_fullscreen() {
        return None;
    }
    let store = &model.store;
    let (maximize, maximize_label) = if window.is_maximized() {
        ("window-restore", store.tr("window.restore"))
    } else {
        ("window-maximize", store.tr("window.maximize"))
    };
    Some(
        div()
            .absolute()
            .top_0()
            .right_0()
            .h(widgets::dp(TOPBAR))
            .flex()
            .items_center()
            .child(
                div()
                    .w(px(1.))
                    .h(widgets::dp(16.))
                    .mr(widgets::dp(2.))
                    .bg(theme::color(cx, "border").opacity(0.8)),
            )
            .child(caption(
                WindowControlArea::Min,
                "window-minimize",
                store.tr("window.minimize"),
                cx,
            ))
            .child(caption(
                WindowControlArea::Max,
                maximize,
                maximize_label,
                cx,
            ))
            .child(caption(
                WindowControlArea::Close,
                "window-close",
                store.tr("window.close"),
                cx,
            )),
    )
}

//! Small pieces shared by the views.

use gpui_kit::component::{
    Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{assets, theme};

/// A design pixel: what the web calls `px`, scaled with the interface zoom.
pub fn dp(value: f32) -> Rems {
    rems(value / 16.0)
}

/// A lucide icon by its file name.
pub fn lucide(name: &str) -> Icon {
    Icon::default().path(SharedString::from(format!("icons/{name}.svg")))
}

pub fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size(rems(size / 16.0))
        .flex_none()
        .text_color(color)
}

/// An agent's mark, or a robot for agents without one.
pub fn agent_icon(agent_id: &str, size: f32, cx: &App) -> AnyElement {
    let dark = theme::is_dark(cx);
    let size = rems(size / 16.0);
    match assets::agent_mark(agent_id, dark) {
        Some((path, true)) => img(path).size(size).flex_none().into_any_element(),
        Some((path, false)) => svg()
            .path(path)
            .size(size)
            .flex_none()
            .text_color(theme::color(cx, "foreground"))
            .into_any_element(),
        None => svg()
            .path("icons/bot.svg")
            .size(size)
            .flex_none()
            .text_color(theme::color(cx, "mutedForeground"))
            .into_any_element(),
    }
}

/// A row that shows or hides what is under it: says which, and a screen reader's expand and
/// collapse do what a click does.
pub fn disclosure(
    element: Stateful<Div>,
    open: bool,
    toggle: impl Fn(&mut App) + 'static,
) -> Stateful<Div> {
    use gpui_kit::accesskit::Action;
    let toggle = std::rc::Rc::new(toggle);
    let collapse = toggle.clone();
    element
        .role(Role::Button)
        .aria_expanded(open)
        .on_a11y_action(Action::Expand, move |_, _, cx| {
            if !open {
                toggle(cx)
            }
        })
        .on_a11y_action(Action::Collapse, move |_, _, cx| {
            if open {
                collapse(cx)
            }
        })
}

/// A menu's trigger opens on mouse down, which assistive technology cannot ask for. A click
/// handler makes it invocable: GPUI answers Invoke with a press at the button's centre.
pub fn invocable(button: Button) -> Button {
    button.on_click(|_, _, _| {})
}

/// A row's title; a plain string also names the row for assistive technology.
pub trait RowTitle: IntoElement {
    fn name(&self) -> Option<SharedString> {
        None
    }
}

impl RowTitle for Div {}

impl RowTitle for SharedString {
    fn name(&self) -> Option<SharedString> {
        Some(self.clone())
    }
}

impl RowTitle for String {
    fn name(&self) -> Option<SharedString> {
        Some(self.clone().into())
    }
}

impl RowTitle for &'static str {
    fn name(&self) -> Option<SharedString> {
        Some((*self).into())
    }
}

/// A square ghost button holding one icon, with a tooltip.
pub fn icon_button(id: impl Into<ElementId>, name: &str, label: impl Into<SharedString>) -> Button {
    Button::new(id.into())
        .ghost()
        .small()
        .icon(lucide(name))
        .tooltip(label.into())
}

/// Text that names itself on hover, for truncated titles.
pub fn with_tooltip(element: Stateful<Div>, text: impl Into<SharedString>) -> Stateful<Div> {
    let text = text.into();
    element.when(!text.is_empty(), |element| {
        element.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
    })
}

const LIGHT: [u32; 16] = [
    0xe7000b, 0xf54900, 0xbb4d00, 0x497d00, 0x008236, 0x007a55, 0x00786f, 0x007595, 0x0069a8,
    0x155dfc, 0x4f39f6, 0x7f22fe, 0x9810fa, 0xc800de, 0xe60076, 0xec003f,
];
const DARK: [u32; 16] = [
    0xff6467, 0xff8904, 0xffb900, 0x9ae600, 0x05df72, 0x00d492, 0x00d5be, 0x00d3f2, 0x00bcff,
    0x51a2ff, 0x7c86ff, 0xa684ff, 0xc27aff, 0xed6aff, 0xfb64b6, 0xff637e,
];

/// The coloured initial of a project, as the web draws it.
pub fn monogram(name: &str, cx: &App) -> Div {
    let seed = name.trim().to_lowercase();
    let seed = if seed.is_empty() { "project" } else { &seed };
    let index = seed.chars().fold(0u32, |index, c| {
        (index.wrapping_mul(31).wrapping_add(c as u32)) % 16
    }) as usize;
    let color: Hsla = rgb(if theme::is_dark(cx) {
        DARK[index]
    } else {
        LIGHT[index]
    })
    .into();
    let letter = name
        .trim()
        .chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "P".to_owned(), |c| c.to_uppercase().to_string());
    div()
        .size(rems(1.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(dp(4.5))
        .bg(color.opacity(0.15))
        .text_color(color)
        .text_size(rems(10.5 / 16.))
        .line_height(rems(1.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(letter)
}

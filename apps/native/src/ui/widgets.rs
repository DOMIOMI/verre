//! Small pieces shared by the views.

use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, Size,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    input::TextareaState,
    spinner::Spinner,
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{assets, theme};

/// A design pixel: what the web calls `px`, scaled with the interface zoom.
pub fn dp(value: f32) -> Rems {
    rems(value / 16.0)
}

/// Changes a box's text as one edit the user can undo, where setting it would forget what they
/// typed before.
pub fn edit_text(
    input: &Entity<TextareaState>,
    next: &str,
    caret: usize,
    window: &mut Window,
    cx: &mut App,
) {
    input.update(cx, |input, cx| {
        let current = input.value();
        if current.as_str() != next {
            let (range, text) = verre_client::composer::changed_range(&current, next);
            input.set_selected_range(range, cx);
            input.replace(text.to_owned(), window, cx);
        }
        input.set_selected_range(caret..caret, cx);
    });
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

/// The web's spinner: the ring arc (see `assets`), turning evenly.
pub fn spinner() -> Spinner {
    Spinner::new().ease(linear)
}

/// A translucent surface as it looks over the window. GPUI draws a shadow under the whole box,
/// so a see-through surface with one would turn grey.
pub fn over_background(surface: Hsla, cx: &App) -> Hsla {
    Rgba::from(theme::color(cx, "background"))
        .blend(surface.into())
        .into()
}

/// The web's `shadow-composer`; in the dark a lit top edge over a deep soft shadow.
pub fn composer_shadow(cx: &App) -> Vec<BoxShadow> {
    let shadow = |color: Hsla, y: f32, blur: f32, spread: f32, inset: bool| BoxShadow {
        color,
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset,
    };
    if theme::is_dark(cx) {
        let lit = theme::color(cx, "foreground").opacity(0.03);
        vec![
            shadow(lit, 1., 0., 0., true),
            shadow(hsla(0., 0., 0., 0.75), 14., 32., -18., false),
        ]
    } else {
        vec![shadow(hsla(0., 0., 0., 0.05), 1., 2., 0., false)]
    }
}

/// An agent's mark, or a robot for agents without one.
pub fn agent_icon(agent_id: &str, size: f32, cx: &App) -> AnyElement {
    let dark = theme::is_dark(cx);
    let mark = assets::agent_mark(agent_id, dark, size);
    let size = rems(size / 16.0);
    let tinted = |path: SharedString, color: Hsla| {
        svg()
            .path(path)
            .size(size)
            .flex_none()
            .text_color(color)
            .into_any_element()
    };
    match mark {
        Some(assets::Mark::Picture(path)) => img(path).size(size).flex_none().into_any_element(),
        Some(assets::Mark::Tinted(path, color)) => tinted(path, rgb(color).into()),
        Some(assets::Mark::Plain(path)) => tinted(path, theme::color(cx, "foreground")),
        None => tinted("icons/bot.svg".into(), theme::color(cx, "mutedForeground")),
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

/// The web's `icon-sm` ghost button: 28px holding a muted 16px icon, with a tooltip.
pub fn icon_button(
    id: impl Into<ElementId>,
    name: &str,
    label: impl Into<SharedString>,
    cx: &App,
) -> Button {
    ghost_icon(id, name, label, cx)
        .with_size(Size::Medium)
        .size(dp(28.))
}

/// The web's `icon-xs`: 24px holding a muted 14px icon.
pub fn icon_button_xs(
    id: impl Into<ElementId>,
    name: &str,
    label: impl Into<SharedString>,
    cx: &App,
) -> Button {
    ghost_icon(id, name, label, cx).small()
}

/// The web's ghost icon button. Its colours are a variant of their own: a colour set on the
/// button itself would also be kept while it is disabled.
fn ghost_icon(
    id: impl Into<ElementId>,
    name: &str,
    label: impl Into<SharedString>,
    cx: &App,
) -> Button {
    let accent = cx.theme().accent;
    let ghost = ButtonCustomVariant::new(cx)
        .foreground(theme::color(cx, "mutedForeground"))
        .hover_foreground(cx.theme().accent_foreground)
        .hover(if cx.theme().mode.is_dark() {
            accent.opacity(0.5)
        } else {
            accent
        })
        .active(cx.theme().secondary_active);
    Button::new(id.into())
        .custom(ghost)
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

/// The coloured initial of a project, as the web draws it. `place` sets apart projects of the
/// same name, which would otherwise share a colour.
pub fn monogram(name: &str, place: Option<&str>, cx: &App) -> Div {
    let seed = format!("{name}{}", place.unwrap_or_default());
    let seed = seed.trim().to_lowercase();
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
    let wide = letter.chars().next().is_some_and(|c| {
        matches!(
            c as u32,
            0x3040..=0x30ff | 0x3400..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff
        )
    });
    div()
        .size(rems(1.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(dp(4.5))
        .bg(color.opacity(0.14))
        .text_color(color)
        .text_size(rems(if wide { 9.5 } else { 10.5 } / 16.))
        .line_height(rems(1.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(letter)
}

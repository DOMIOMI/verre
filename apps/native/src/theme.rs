//! Verre's palettes on the component library's theme.

use std::sync::OnceLock;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Entity, Global, Hsla, Rgba, SharedString, Window};
use verre_client::theme::{self, Mode, Palette};

use crate::model::Model;

/// Web defaults, used when the preference leaves the font unset.
struct Defaults {
    sans: &'static str,
    mono: &'static str,
    serif: &'static str,
}

/// Filled by `apply`, which runs before anything is drawn.
static DEFAULTS: OnceLock<Defaults> = OnceLock::new();

#[cfg(target_os = "windows")]
fn find_defaults(_: &App) -> Defaults {
    Defaults {
        sans: "Segoe UI",
        mono: "Consolas",
        serif: "Georgia",
    }
}

#[cfg(target_os = "macos")]
fn find_defaults(_: &App) -> Defaults {
    Defaults {
        sans: ".SystemUIFont",
        mono: "Menlo",
        serif: "serif",
    }
}

/// Distributions differ in what they ship, and a missing family is drawn with a face that has
/// neither bold nor italic, so the first installed one is taken.
#[cfg(all(unix, not(target_os = "macos")))]
fn find_defaults(cx: &App) -> Defaults {
    let installed = cx.text_system().all_font_names();
    let first = |names: [&'static str; 3]| {
        names
            .into_iter()
            .find(|name| installed.iter().any(|font| font == name))
            .unwrap_or(names[0])
    };
    Defaults {
        sans: first(["Noto Sans", "Liberation Sans", "DejaVu Sans"]),
        mono: first(["Liberation Mono", "DejaVu Sans Mono", "Noto Sans Mono"]),
        serif: first(["Noto Serif", "Liberation Serif", "DejaVu Serif"]),
    }
}
pub struct Colors(pub Palette);

impl Global for Colors {}

/// A palette role as a GPUI colour.
pub fn color(cx: &App, role: &str) -> Hsla {
    let rgba = cx.global::<Colors>().0.get(role);
    Rgba {
        r: rgba.r,
        g: rgba.g,
        b: rgba.b,
        a: rgba.a,
    }
    .into()
}

pub fn is_dark(cx: &App) -> bool {
    cx.global::<Colors>().0.mode == Mode::Dark
}

fn hsla(palette: &Palette, role: &str) -> Hsla {
    let rgba = palette.get(role);
    Rgba {
        r: rgba.r,
        g: rgba.g,
        b: rgba.b,
        a: rgba.a,
    }
    .into()
}

fn mixed(palette: &Palette, role: &str, share: f32, into: &str) -> Hsla {
    let mix = palette.get(role).mix(share, palette.get(into));
    Rgba {
        r: mix.r,
        g: mix.g,
        b: mix.b,
        a: mix.a,
    }
    .into()
}

fn first_family(list: &str, fallback: &str) -> SharedString {
    list.split(',')
        .map(|name| name.trim().trim_matches(['"', '\'']))
        .find(|name| !name.is_empty())
        .unwrap_or(fallback)
        .to_owned()
        .into()
}

/// The family chat text is drawn in.
pub fn chat_font(model: &Model) -> SharedString {
    use verre_client::prefs::FontStyle;
    let defaults = DEFAULTS.get().expect("theme::apply runs first");
    match model.store.ui.font_style {
        FontStyle::Sans => first_family(&model.store.ui.font_sans, defaults.sans),
        FontStyle::Serif => defaults.serif.into(),
        FontStyle::Mono => first_family(&model.store.ui.font_mono, defaults.mono),
    }
}

pub fn apply(model: &Entity<Model>, window: Option<&mut Window>, cx: &mut App) {
    let defaults = DEFAULTS.get_or_init(|| find_defaults(cx));
    let model = model.read(cx);
    let (mode, tokens) = model.theme_preview.clone().unwrap_or_else(|| {
        theme::resolve(
            &model.store.ui.theme_id,
            &model.store.ui.custom_themes,
            model.mode(),
        )
    });
    let palette = Palette::new(&tokens, mode);
    let font_family = first_family(&model.store.ui.font_sans, defaults.sans);
    let mono_family = first_family(&model.store.ui.font_mono, defaults.mono);
    let zoom = model.store.ui.ui_zoom as f32;
    let component_mode = if mode == Mode::Dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(component_mode, window, cx);
    let p = &palette;
    // `update` is the write path that keeps the component tokens in step with the colours.
    Theme::update(cx, |theme| {
        theme.font_family = font_family;
        theme.mono_font_family = mono_family;
        // The rem size: one web pixel at the current zoom is `dp(1.)`.
        theme.font_size = gpui_kit::px(16.0 * zoom);
        theme.radius = gpui_kit::px(8.0);
        theme.radius_lg = gpui_kit::px(12.0);
        theme.shadow = true;
        let c = &mut theme.colors;
        c.background = hsla(p, "background");
        c.foreground = hsla(p, "foreground");
        c.border = hsla(p, "border");
        c.input = hsla(p, "input");
        c.ring = hsla(p, "ring");
        c.caret = hsla(p, "foreground");
        c.muted = hsla(p, "muted");
        c.muted_foreground = hsla(p, "mutedForeground");
        c.accent = hsla(p, "accent");
        c.accent_foreground = hsla(p, "accentForeground");
        c.popover = hsla(p, "popover");
        c.popover_foreground = hsla(p, "foreground");
        c.primary = hsla(p, "primary");
        c.primary_foreground = hsla(p, "primaryForeground");
        c.primary_hover = mixed(p, "primary", 0.9, "background");
        c.primary_active = mixed(p, "primary", 0.85, "background");
        c.button_primary = c.primary;
        c.button_primary_foreground = c.primary_foreground;
        c.button_primary_hover = c.primary_hover;
        c.button_primary_active = c.primary_active;
        c.secondary = hsla(p, "secondary");
        c.secondary_foreground = hsla(p, "secondaryForeground");
        c.secondary_hover = hsla(p, "accent");
        c.secondary_active = hsla(p, "accent");
        c.danger = hsla(p, "error");
        c.danger_foreground = hsla(p, "errorForeground");
        c.success = hsla(p, "success");
        c.success_foreground = hsla(p, "successForeground");
        c.warning = hsla(p, "warning");
        c.warning_foreground = hsla(p, "warningForeground");
        c.info = hsla(p, "info");
        c.info_foreground = hsla(p, "infoForeground");
        c.link = hsla(p, "primary");
        c.link_hover = c.primary_hover;
        c.link_active = c.primary_active;
        c.selection = hsla(p, "primary").opacity(0.28);
        c.scrollbar = gpui_kit::transparent_black();
        c.scrollbar_thumb = hsla(p, "scrollbarThumb");
        c.scrollbar_thumb_hover = hsla(p, "scrollbarThumbHover");
        c.list = hsla(p, "popover");
        c.list_hover = hsla(p, "accent");
        c.list_active = hsla(p, "accent");
        c.list_active_border = gpui_kit::transparent_black();
        c.sidebar = hsla(p, "sidebar");
        c.sidebar_foreground = hsla(p, "sidebarForeground");
        c.sidebar_border = hsla(p, "sidebarBorder");
        c.sidebar_accent = hsla(p, "sidebarRowHover");
        c.sidebar_accent_foreground = hsla(p, "sidebarForeground");
        c.title_bar = hsla(p, "background");
        c.title_bar_border = hsla(p, "border");
        c.window_border = hsla(p, "border");
        c.table = hsla(p, "background");
        c.table_head = hsla(p, "muted");
        c.table_head_foreground = hsla(p, "foreground");
        c.table_row_border = hsla(p, "border");
        c.group_box = hsla(p, "card");
    });
    cx.set_global(Colors(palette));
    cx.refresh_windows();
}

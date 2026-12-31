//! Verre's palettes on the component library's theme.

use std::sync::OnceLock;

use gpui_kit::base::Root;
use gpui_kit::component::{Theme, ThemeMode, scroll::ScrollbarMode};
use gpui_kit::{
    App, Entity, FontFallbacks, Global, Hsla, Rgba, SharedString, Styled as _, Window, relative,
};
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

/// Bundled, and what the web uses, so text looks the same on every system.
const SANS: &str = "Inter";

#[cfg(target_os = "windows")]
fn find_defaults(_: &App) -> Defaults {
    Defaults {
        sans: SANS,
        mono: "Consolas",
        serif: "Georgia",
    }
}

#[cfg(target_os = "macos")]
fn find_defaults(_: &App) -> Defaults {
    Defaults {
        sans: SANS,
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
        sans: SANS,
        mono: first(["Liberation Mono", "DejaVu Sans Mono", "Noto Sans Mono"]),
        serif: first(["Noto Serif", "Liberation Serif", "DejaVu Serif"]),
    }
}

/// Where Inter and the code font leave CJK, in the web's order.
#[cfg(not(all(unix, not(target_os = "macos"))))]
fn cjk(_: &str, _: &App) -> Vec<String> {
    ["Microsoft YaHei UI", "PingFang SC"]
        .map(str::to_owned)
        .to_vec()
}

/// The installed sans families for CJK, the one drawn for the interface's language first. Without
/// one named, a weight the family lacks is taken from any other, often a serif.
#[cfg(all(unix, not(target_os = "macos")))]
fn cjk(language: &str, cx: &App) -> Vec<String> {
    let first = match language {
        "zh-Hant" => "TC",
        "ja" => "JP",
        "ko" => "KR",
        _ => "SC",
    };
    let installed = cx.text_system().all_font_names();
    let regions = ["SC", "TC", "JP", "KR"];
    std::iter::once(first)
        .chain(regions.into_iter().filter(|region| *region != first))
        .flat_map(|region| {
            let adobe = match region {
                "JP" => "Source Han Sans".to_owned(),
                "KR" => "Source Han Sans K".to_owned(),
                region => format!("Source Han Sans {region}"),
            };
            [
                format!("Noto Sans CJK {region}"),
                format!("Noto Sans {region}"),
                adobe,
            ]
        })
        .chain(["WenQuanYi Micro Hei", "Droid Sans Fallback"].map(str::to_owned))
        .filter(|name| installed.contains(name))
        .collect()
}

/// What all of a window's text inherits: the web's line height and where CJK goes.
///
/// The web's CSS asks for Inter's cv11 and ss01 too, but the Inter it ships lacks them, so it
/// draws the default glyphs and so does this.
pub fn style_root(language: &str, window: &mut Window, cx: &mut App) {
    let cjk = cjk(language, cx);
    cx.set_global(Cjk(cjk.clone()));
    Root::update(window, cx, |root, _, cx| {
        let text = &mut root.style().text;
        text.line_height = Some(relative(10. / 7.));
        text.font_fallbacks = Some(FontFallbacks::from_fonts(cjk));
        cx.notify();
    });
}
/// Where the interface's text goes for CJK, for what is drawn outside of it.
struct Cjk(Vec<String>);

impl Global for Cjk {}

pub fn cjk_fonts(cx: &App) -> &[String] {
    cx.try_global::<Cjk>().map_or(&[], |fonts| &fonts.0)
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

/// The interface's size: its rem size, which `apply` sets.
pub fn scale(cx: &App) -> f32 {
    Theme::global(cx).font_size.into()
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
    let name = list
        .split(',')
        .map(|name| name.trim().trim_matches(['"', '\'']))
        .find(|name| !name.is_empty())
        .unwrap_or(fallback);
    // The web's name for the bundled Inter.
    if name == "Inter Variable" {
        SANS.into()
    } else {
        name.to_owned().into()
    }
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
        // As on the web, only while the pointer is on it or the view is moving.
        theme.scrollbar_mode = ScrollbarMode::Hover;
        let c = &mut theme.colors;
        c.background = hsla(p, "background");
        // The web dims behind dialogs with a blurred 60%; unblurred needs a little more.
        c.overlay = hsla(p, "background").opacity(0.7);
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
        c.link = hsla(p, "infoForeground");
        // A shade off, so the one link under the pointer stands out.
        c.link_hover = mixed(p, "infoForeground", 0.6, "foreground");
        c.link_active = c.link_hover;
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

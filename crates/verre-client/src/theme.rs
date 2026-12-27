//! Port of `apps/web/src/styles/themes.ts`: built-in palettes (generated into JSON by
//! `scripts/gen-native-assets.mjs`), derivation of custom themes, and the CSS colour syntax they
//! use.

mod css_colors;
pub mod edit;

use std::{collections::BTreeMap, sync::OnceLock};

use serde::Deserialize;
use serde_json::Value;

const SOURCE: &str = include_str!("../assets/themes.json");

/// Every palette role, as `themes.ts` names them.
pub const ROLES: [&str; 44] = [
    "background",
    "sidebar",
    "card",
    "surfaceRaised",
    "popover",
    "foreground",
    "mutedForeground",
    "primary",
    "primaryForeground",
    "secondary",
    "secondaryForeground",
    "muted",
    "accent",
    "accentForeground",
    "border",
    "input",
    "ring",
    "messageSurface",
    "messageForeground",
    "messageAction",
    "messageActionForeground",
    "messageActionHover",
    "codeBackground",
    "sidebarForeground",
    "sidebarMutedForeground",
    "sidebarRowHover",
    "sidebarRowActive",
    "sidebarBorder",
    "scrollbarThumb",
    "scrollbarThumbHover",
    "error",
    "errorForeground",
    "errorSurface",
    "warning",
    "warningForeground",
    "warningSurface",
    "info",
    "infoForeground",
    "success",
    "successForeground",
    "diffAddition",
    "diffDeletion",
    "diffAdditionForeground",
    "diffDeletionForeground",
];

pub type Tokens = BTreeMap<String, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Light => "light",
            Mode::Dark => "dark",
        }
    }

    fn other(self) -> Self {
        match self {
            Mode::Light => Mode::Dark,
            Mode::Dark => Mode::Light,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltIn {
    pub id: String,
    pub name_key: String,
    pub category: String,
    pub swatch: BTreeMap<String, Vec<String>>,
    pub light: Tokens,
    pub dark: Tokens,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Catalogue {
    default_theme_id: String,
    themes: Vec<BuiltIn>,
    #[cfg_attr(not(test), allow(dead_code))]
    vectors: Vec<Value>,
}

fn catalogue() -> &'static Catalogue {
    static CATALOGUE: OnceLock<Catalogue> = OnceLock::new();
    CATALOGUE.get_or_init(|| serde_json::from_str(SOURCE).expect("the themes are valid JSON"))
}

pub fn built_in() -> &'static [BuiltIn] {
    &catalogue().themes
}

pub fn default_id() -> &'static str {
    &catalogue().default_theme_id
}

pub fn find_built_in(id: &str) -> Option<&'static BuiltIn> {
    built_in().iter().find(|theme| theme.id == id)
}

/// sRGB with straight alpha, each channel in 0..=1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const TRANSPARENT: Rgba = Rgba {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 0.,
    };

    pub const fn opaque(r: f32, g: f32, b: f32) -> Self {
        Rgba { r, g, b, a: 1. }
    }

    pub fn to_hex(self) -> String {
        let byte = |c: f32| (c.clamp(0., 1.) * 255.).round() as u8;
        format!(
            "#{:02x}{:02x}{:02x}",
            byte(self.r),
            byte(self.g),
            byte(self.b)
        )
    }

    /// `color-mix(in srgb, self share, other)`, interpolating premultiplied channels.
    pub fn mix(self, share: f32, other: Rgba) -> Rgba {
        let share = share.clamp(0., 1.);
        let a = self.a * share + other.a * (1. - share);
        if a <= 0. {
            return Rgba::TRANSPARENT;
        }
        let channel = |x: f32, y: f32| (x * self.a * share + y * other.a * (1. - share)) / a;
        Rgba {
            r: channel(self.r, other.r),
            g: channel(self.g, other.g),
            b: channel(self.b, other.b),
            a,
        }
    }

    pub fn with_alpha(self, a: f32) -> Rgba {
        Rgba { a, ..self }
    }
}

fn hex(value: &str) -> Option<Rgba> {
    let digits = value.strip_prefix('#')?;
    if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let pair = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    let single = |at: usize| u8::from_str_radix(&digits[at..at + 1].repeat(2), 16).ok();
    let (r, g, b, a) = match digits.len() {
        3 => (single(0)?, single(1)?, single(2)?, 255),
        4 => (single(0)?, single(1)?, single(2)?, single(3)?),
        6 => (pair(0)?, pair(2)?, pair(4)?, 255),
        8 => (pair(0)?, pair(2)?, pair(4)?, pair(6)?),
        _ => return None,
    };
    let unit = |c: u8| c as f32 / 255.;
    Some(Rgba {
        r: unit(r),
        g: unit(g),
        b: unit(b),
        a: unit(a),
    })
}

/// `12%` as a fraction of `full`, or a plain number.
fn number(value: &str, full: f32) -> Option<f32> {
    let value = value.trim();
    if value == "none" {
        return Some(0.);
    }
    match value.strip_suffix('%') {
        Some(percent) => percent.parse::<f32>().ok().map(|p| p / 100. * full),
        None => value.parse().ok(),
    }
}

fn arguments<'a>(value: &'a str, function: &str) -> Option<&'a str> {
    value
        .strip_prefix(function)?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')
}

fn channels(body: &str) -> (Vec<&str>, Option<&str>) {
    let (main, alpha) = match body.split_once('/') {
        Some((main, alpha)) => (main, Some(alpha)),
        None => (body, None),
    };
    let parts: Vec<_> = main
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|part| !part.is_empty())
        .collect();
    (parts, alpha)
}

fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0., 1.);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1. / 2.4) - 0.055
    }
}

fn oklab(l: f32, a: f32, b: f32) -> Rgba {
    let lms = [
        l + 0.396_337_78 * a + 0.215_803_76 * b,
        l - 0.105_561_346 * a - 0.063_854_17 * b,
        l - 0.089_484_18 * a - 1.291_485_5 * b,
    ]
    .map(|v| v * v * v);
    let [x, y, z] = lms;
    Rgba::opaque(
        linear_to_srgb(4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z),
        linear_to_srgb(-1.268_438 * x + 2.609_757_4 * y - 0.341_319_4 * z),
        linear_to_srgb(-0.004_196_086 * x - 0.703_418_6 * y + 1.707_614_7 * z),
    )
}

/// Splits `color-mix` arguments at top-level commas.
fn split_commas(body: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (at, c) in body.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(body[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(body[start..].trim());
    parts
}

fn mix_part(part: &str) -> Option<(Rgba, Option<f32>)> {
    if let Some((color, last)) = part.rsplit_once(char::is_whitespace) {
        if last.ends_with('%') {
            return Some((parse_color(color)?, number(last, 1.)));
        }
    }
    Some((parse_color(part)?, None))
}

/// The colour syntaxes themes use: hex, `rgb()`, `hsl()`, `hwb()`, `oklch()`, `oklab()`,
/// `color-mix(in srgb, ...)`, named colours and `transparent`.
pub fn parse_color(value: &str) -> Option<Rgba> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("transparent") {
        return Some(Rgba::TRANSPARENT);
    }
    if let Some(color) = css_colors::named(value).or_else(|| css_colors::functional(value)) {
        return Some(color);
    }
    if value.starts_with('#') {
        return hex(value);
    }
    if let Some(body) = arguments(value, "rgb").or_else(|| arguments(value, "rgba")) {
        let (parts, slash) = channels(body);
        let alpha = match (slash, parts.get(3)) {
            (Some(alpha), _) => number(alpha, 1.)?,
            (None, Some(alpha)) => number(alpha, 1.)?,
            (None, None) => 1.,
        };
        let channel = |index: usize| Some(number(parts.get(index)?, 255.)? / 255.);
        return Some(Rgba {
            r: channel(0)?,
            g: channel(1)?,
            b: channel(2)?,
            a: alpha,
        });
    }
    if let Some(body) = arguments(value, "oklch") {
        let (parts, alpha) = channels(body);
        let l = number(parts.first()?, 1.)?;
        let c = number(parts.get(1)?, 0.4)?;
        let h = number(
            parts.get(2).map_or("0", |h| h.trim_end_matches("deg")),
            360.,
        )?;
        let radians = h.to_radians();
        let color = oklab(l, c * radians.cos(), c * radians.sin());
        return Some(color.with_alpha(alpha.map_or(Some(1.), |a| number(a, 1.))?));
    }
    if let Some(body) = arguments(value, "oklab") {
        let (parts, alpha) = channels(body);
        let color = oklab(
            number(parts.first()?, 1.)?,
            number(parts.get(1)?, 0.4)?,
            number(parts.get(2)?, 0.4)?,
        );
        return Some(color.with_alpha(alpha.map_or(Some(1.), |a| number(a, 1.))?));
    }
    if let Some(body) = arguments(value, "color-mix") {
        let parts = split_commas(body);
        if parts.len() != 3 || parts[0] != "in srgb" {
            return None;
        }
        let (first, first_share) = mix_part(parts[1])?;
        let (second, second_share) = mix_part(parts[2])?;
        let (share, total) = match (first_share, second_share) {
            (Some(a), Some(b)) => (a / (a + b).max(f32::EPSILON), (a + b).min(1.)),
            (Some(a), None) => (a, 1.),
            (None, Some(b)) => (1. - b, 1.),
            (None, None) => (0.5, 1.),
        };
        let mut mixed = first.mix(share, second);
        mixed.a *= total;
        return Some(mixed);
    }
    None
}

fn mix(a: &str, share: u32, b: &str) -> String {
    format!("color-mix(in srgb, {a} {share}%, {b})")
}

fn hex_channels(color: &str) -> Option<[f32; 3]> {
    let color = color.trim();
    (color.len() == 7 && color.starts_with('#'))
        .then(|| hex(color))
        .flatten()
        .map(|c| [c.r, c.g, c.b])
}

fn luminance(color: &str) -> Option<f32> {
    let [r, g, b] = hex_channels(color)?.map(|c| {
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    Some(0.2126 * r + 0.7152 * g + 0.0722 * b)
}

/// Fills every role a palette leaves out with colours mixed from the ones it has.
pub fn complete_tokens(base: &Tokens, mode: Mode) -> Tokens {
    let dark = mode == Mode::Dark;
    let get = |role: &str| base.get(role).cloned();
    let background = get("background").unwrap_or_default();
    let foreground = get("foreground").unwrap_or_default();
    let primary = get("primary").unwrap_or_default();
    let (bg, fg) = (background.as_str(), foreground.as_str());
    let pick = |dark_value: u32, light_value: u32| if dark { dark_value } else { light_value };
    let sidebar = get("sidebar").unwrap_or_else(|| {
        if dark {
            mix(fg, 3, bg)
        } else {
            format!("color-mix(in srgb, {fg} 2.5%, {bg})")
        }
    });
    let card = get("card").unwrap_or_else(|| {
        if dark {
            mix(fg, 4, bg)
        } else {
            mix("#ffffff", 60, bg)
        }
    });
    let surface_raised = get("surfaceRaised").unwrap_or_else(|| card.clone());
    let primary_foreground = get("primaryForeground").unwrap_or_else(|| {
        let dark_text = if hex_channels(bg).is_some() {
            bg.to_owned()
        } else {
            "#111111".into()
        };
        match luminance(&primary) {
            Some(value) if value > 0.36 => dark_text,
            Some(_) => "#ffffff".into(),
            None if dark => dark_text,
            None => "#ffffff".into(),
        }
    });
    let muted_foreground = get("mutedForeground").unwrap_or_else(|| mix(fg, pick(64, 62), bg));

    let mut out = base.clone();
    let mut set = |role: &str, value: String| {
        out.insert(role.to_owned(), value);
    };
    set(
        "bgHex",
        get("bgHex").unwrap_or_else(|| {
            if hex_channels(bg).is_some() {
                bg.to_lowercase()
            } else if dark {
                "#111111".into()
            } else {
                "#fafafa".into()
            }
        }),
    );
    set("background", background.clone());
    set("sidebar", sidebar.clone());
    set("card", card.clone());
    set("surfaceRaised", surface_raised.clone());
    set("popover", get("popover").unwrap_or(surface_raised));
    set("foreground", foreground.clone());
    set("mutedForeground", muted_foreground.clone());
    set("primary", primary.clone());
    set("primaryForeground", primary_foreground.clone());
    let fallbacks: [(&str, String); 20] = [
        ("secondary", mix(fg, pick(6, 5), bg)),
        ("secondaryForeground", foreground.clone()),
        ("muted", mix(fg, pick(5, 4), bg)),
        ("accent", mix(fg, pick(9, 7), bg)),
        ("accentForeground", foreground.clone()),
        ("border", mix(fg, pick(13, 12), bg)),
        ("input", mix(fg, pick(19, 18), bg)),
        ("ring", primary.clone()),
        ("messageSurface", mix(fg, pick(10, 8), bg)),
        ("messageForeground", foreground.clone()),
        ("messageAction", primary.clone()),
        ("messageActionForeground", primary_foreground),
        ("messageActionHover", mix(&primary, 90, bg)),
        ("codeBackground", mix(&card, 70, bg)),
        ("sidebarForeground", foreground.clone()),
        ("sidebarMutedForeground", muted_foreground),
        ("sidebarRowHover", mix(fg, pick(7, 6), &sidebar)),
        (
            "sidebarRowActive",
            if dark {
                mix(fg, 11, &sidebar)
            } else {
                mix("#ffffff", 70, &sidebar)
            },
        ),
        ("scrollbarThumb", mix(fg, pick(26, 18), "transparent")),
        ("scrollbarThumbHover", mix(fg, pick(38, 30), "transparent")),
    ];
    for (role, value) in fallbacks {
        set(role, get(role).unwrap_or(value));
    }
    set(
        "sidebarBorder",
        get("sidebarBorder")
            .or_else(|| get("border"))
            .unwrap_or_else(|| mix(fg, pick(11, 10), &sidebar)),
    );
    out
}

/// Status and diff colours the stylesheet supplies for palettes that leave them out.
fn stylesheet(role: &str, mode: Mode) -> Option<String> {
    let dark = mode == Mode::Dark;
    let pick = |light: &str, night: &str| if dark { night } else { light }.to_owned();
    const RED_500: &str = "oklch(0.637 0.237 25.331)";
    const EMERALD_500: &str = "oklch(0.696 0.17 162.48)";
    Some(match role {
        "error" => pick(
            RED_500,
            "color-mix(in srgb, oklch(0.637 0.237 25.331) 90%, white)",
        ),
        "errorForeground" => pick("oklch(0.505 0.213 27.518)", "oklch(0.704 0.191 22.216)"),
        "warning" => "oklch(0.769 0.188 70.08)".into(),
        "warningForeground" => pick("oklch(0.555 0.163 48.998)", "oklch(0.828 0.189 84.429)"),
        "info" => "oklch(0.623 0.214 259.815)".into(),
        "infoForeground" => pick("oklch(0.488 0.243 264.376)", "oklch(0.707 0.165 254.624)"),
        "success" => EMERALD_500.into(),
        "successForeground" => pick("oklch(0.508 0.118 165.612)", "oklch(0.765 0.177 163.223)"),
        "diffAddition" => {
            let share = if dark { 14 } else { 12 };
            mix(EMERALD_500, share, "transparent")
        }
        "diffDeletion" => {
            let share = if dark { 14 } else { 10 };
            mix(RED_500, share, "transparent")
        }
        "diffAdditionForeground" => {
            pick("oklch(0.508 0.118 165.612)", "oklch(0.765 0.177 163.223)")
        }
        "diffDeletionForeground" => pick("oklch(0.505 0.213 27.518)", "oklch(0.704 0.191 22.216)"),
        _ => return None,
    })
}

/// Every role of a palette resolved to a colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    pub mode: Mode,
    colors: BTreeMap<&'static str, Rgba>,
}

impl Palette {
    pub fn new(tokens: &Tokens, mode: Mode) -> Self {
        let resolve = |role: &str| {
            tokens
                .get(role)
                .cloned()
                .or_else(|| stylesheet(role, mode))
                .and_then(|value| parse_color(&value))
        };
        let mut colors = BTreeMap::new();
        for role in ROLES {
            if let Some(color) = resolve(role) {
                colors.insert(role, color);
            }
        }
        for (surface, base, share) in [
            ("errorSurface", "error", 16),
            ("warningSurface", "warning", 16),
        ] {
            if !colors.contains_key(surface) {
                if let Some(color) = colors.get(base).copied() {
                    let share = if mode == Mode::Dark { share } else { 8 };
                    colors.insert(surface, color.mix(share as f32 / 100., Rgba::TRANSPARENT));
                }
            }
        }
        Self { mode, colors }
    }

    pub fn get(&self, role: &str) -> Rgba {
        debug_assert!(ROLES.contains(&role), "unknown role {role}");
        self.colors.get(role).copied().unwrap_or_else(|| {
            if self.mode == Mode::Dark {
                Rgba::opaque(1., 1., 1.)
            } else {
                Rgba::opaque(0., 0., 0.)
            }
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
struct Seed {
    background: String,
    sidebar: String,
    primary: String,
    foreground: String,
    card: String,
    #[serde(rename = "messageSurface")]
    message_surface: String,
}

impl Seed {
    fn tokens(&self) -> Tokens {
        [
            ("background", &self.background),
            ("sidebar", &self.sidebar),
            ("primary", &self.primary),
            ("foreground", &self.foreground),
            ("card", &self.card),
            ("messageSurface", &self.message_surface),
        ]
        .into_iter()
        .map(|(role, value)| (role.to_owned(), value.clone()))
        .collect()
    }
}

fn strings(value: Option<&Value>) -> Tokens {
    value
        .and_then(Value::as_object)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

/// The mode a saved theme renders in and its palette. `themes` are the custom themes as the web
/// client stores them.
pub fn resolve(id: &str, themes: &[Value], preferred: Mode) -> (Mode, Tokens) {
    let builtin = |id: &str, mode: Mode| {
        let theme = find_built_in(id)
            .or_else(|| find_built_in(default_id()))
            .expect("the default theme exists");
        match mode {
            Mode::Light => theme.light.clone(),
            Mode::Dark => theme.dark.clone(),
        }
    };
    if find_built_in(id).is_some() {
        return (preferred, builtin(id, preferred));
    }
    let Some(theme) = themes
        .iter()
        .find(|theme| theme.get("id").and_then(Value::as_str) == Some(id))
    else {
        return (preferred, builtin(default_id(), preferred));
    };
    let mode = match theme.get("appearance").and_then(Value::as_str) {
        Some("light") => Mode::Light,
        Some("dark") => Mode::Dark,
        _ => preferred,
    };
    let seed = |mode: Mode| {
        theme
            .get(mode.name())
            .and_then(|seed| serde_json::from_value::<Seed>(seed.clone()).ok())
    };
    let base = match seed(mode).or_else(|| seed(mode.other())) {
        Some(seed) => seed.tokens(),
        None => {
            let default = builtin(default_id(), mode);
            [
                "background",
                "sidebar",
                "primary",
                "foreground",
                "card",
                "messageSurface",
            ]
            .into_iter()
            .filter_map(|role| Some((role.to_owned(), default.get(role)?.clone())))
            .collect()
        }
    };
    let mut tokens = complete_tokens(&base, mode);
    let overrides = strings(theme.get("overrides").and_then(|all| all.get(mode.name())));
    tokens.extend(overrides);
    if let Some(background) = tokens
        .get("background")
        .and_then(|value| parse_color(value))
    {
        tokens.insert("bgHex".into(), background.to_hex());
    }
    (mode, tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(value: &str, expected: &str) {
        let color = parse_color(value).unwrap_or_else(|| panic!("{value} does not parse"));
        assert_eq!(color.to_hex(), expected, "{value}");
    }

    #[test]
    fn parses_the_css_colour_syntaxes_themes_use() {
        close("#abc", "#aabbcc");
        close("rgb(217 217 217)", "#d9d9d9");
        close("oklch(0.628 0.2577 29.23)", "#ff0000");
        close("oklch(1 0 0)", "#ffffff");
        close("color-mix(in srgb, #000000 50%, #ffffff)", "#808080");
        let faded = parse_color("color-mix(in srgb, #ff0000 20%, transparent)").unwrap();
        assert_eq!(faded.to_hex(), "#ff0000");
        assert!((faded.a - 0.2).abs() < 1e-6);
        assert!((parse_color("rgb(255 255 255 / 36%)").unwrap().a - 0.36).abs() < 1e-6);
        assert_eq!(parse_color("var(--x)"), None);
    }

    #[test]
    fn every_built_in_colour_parses() {
        for theme in built_in() {
            for tokens in [&theme.light, &theme.dark] {
                for (role, value) in tokens {
                    assert!(parse_color(value).is_some(), "{} {role}: {value}", theme.id);
                }
            }
        }
    }

    #[test]
    fn derivation_matches_the_web() {
        let vectors = &catalogue().vectors;
        assert!(!vectors.is_empty());
        for vector in vectors {
            let seed: Seed = serde_json::from_value(vector["seed"].clone()).unwrap();
            let mode = if vector["mode"] == "dark" {
                Mode::Dark
            } else {
                Mode::Light
            };
            assert_eq!(
                complete_tokens(&seed.tokens(), mode),
                strings(vector.get("tokens")),
                "{seed:?} {mode:?}"
            );
        }
    }
}

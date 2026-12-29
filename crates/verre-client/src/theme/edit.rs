//! Custom themes: creating, editing, importing and exporting them, in the stored format of
//! `apps/web/src/styles/themes.ts`.

use std::hash::{BuildHasher, Hasher};

use serde_json::{json, Map, Value};

use super::{
    complete_tokens, default_id, find_built_in, luminance, parse_color, BuiltIn, Mode, Rgba,
    Tokens, ROLES,
};

/// The colours a custom theme is derived from.
pub const SEED_ROLES: [&str; 6] = [
    "background",
    "sidebar",
    "primary",
    "foreground",
    "card",
    "messageSurface",
];

/// Roles derived from each seed. Changing a seed drops imported overrides for them, so the change
/// shows instead of being masked by colours tuned for the old seed.
pub fn seed_dependents(role: &str) -> &'static [&'static str] {
    match role {
        "background" => &[
            "secondary",
            "muted",
            "accent",
            "border",
            "input",
            "codeBackground",
            "scrollbarThumb",
            "scrollbarThumbHover",
            "messageActionHover",
        ],
        "sidebar" => &["sidebarRowHover", "sidebarRowActive", "sidebarBorder"],
        "primary" => &[
            "primaryForeground",
            "ring",
            "messageAction",
            "messageActionForeground",
            "messageActionHover",
        ],
        "foreground" => &[
            "mutedForeground",
            "secondaryForeground",
            "accentForeground",
            "messageForeground",
            "sidebarForeground",
            "sidebarMutedForeground",
            "border",
            "input",
            "secondary",
            "muted",
            "accent",
            "scrollbarThumb",
            "scrollbarThumbHover",
        ],
        "card" => &["surfaceRaised", "popover", "codeBackground"],
        _ => &[],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
    Both,
}

impl Appearance {
    pub fn name(self) -> &'static str {
        match self {
            Appearance::Light => "light",
            Appearance::Dark => "dark",
            Appearance::Both => "both",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "light" => Some(Appearance::Light),
            "dark" => Some(Appearance::Dark),
            "both" => Some(Appearance::Both),
            _ => None,
        }
    }

    pub fn includes(self, mode: Mode) -> bool {
        match self {
            Appearance::Both => true,
            Appearance::Light => mode == Mode::Light,
            Appearance::Dark => mode == Mode::Dark,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CustomTheme {
    pub id: String,
    pub name: String,
    pub appearance: Appearance,
    /// Seed colours by role, per mode.
    pub light: Option<Tokens>,
    pub dark: Option<Tokens>,
    pub light_overrides: Tokens,
    pub dark_overrides: Tokens,
}

const UNSAFE: [&str; 7] = ["var", "url", "attr", "env", "expression", "image", "calc"];

/// Plain colour values only: nothing that reaches beyond a colour.
pub fn is_safe_color(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || value.len() > 120 {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    let calls = |name: &str| {
        lower
            .match_indices(name)
            .any(|(at, _)| lower[at + name.len()..].trim_start().starts_with('('))
    };
    if UNSAFE.iter().any(|name| calls(name))
        || value.contains([';', '{', '}', '<', '>', '"', '\'', '\\', '@', '!'])
    {
        return false;
    }
    parse_color(value).is_some()
}

/// `#rrggbb` of a colour, blended over white when it is translucent.
pub fn resolve_hex(value: &str) -> Option<String> {
    let color = parse_color(value)?;
    let white = Rgba::opaque(1., 1., 1.);
    let over = |c: f32, w: f32| c * color.a + w * (1. - color.a);
    Some(
        Rgba::opaque(
            over(color.r, white.r),
            over(color.g, white.g),
            over(color.b, white.b),
        )
        .to_hex(),
    )
}

/// WCAG contrast of two `#rrggbb` colours.
pub fn contrast_ratio(a: &str, b: &str) -> Option<f32> {
    let (a, b) = (luminance(a)?, luminance(b)?);
    Some((a.max(b) + 0.05) / (a.min(b) + 0.05))
}

/// The text contrast on the canvas, when it is below the 4.5:1 that stays readable.
pub fn low_contrast_ratio(tokens: &Tokens) -> Option<f32> {
    let hex = |role: &str| tokens.get(role).and_then(|value| resolve_hex(value));
    contrast_ratio(&hex("foreground")?, &hex("background")?).filter(|ratio| *ratio < 4.5)
}

pub fn seed_from_tokens(tokens: &Tokens) -> Tokens {
    SEED_ROLES
        .iter()
        .filter_map(|role| {
            let value = tokens.get(*role)?;
            let hex = resolve_hex(value).unwrap_or_else(|| value.clone());
            Some((role.to_string(), hex))
        })
        .collect()
}

fn without_seeds(tokens: &Tokens) -> Tokens {
    tokens
        .iter()
        .filter(|(role, _)| *role != "bgHex" && !SEED_ROLES.contains(&role.as_str()))
        .map(|(role, value)| (role.clone(), value.clone()))
        .collect()
}

fn base36(mut value: u64) -> String {
    let mut out = Vec::new();
    loop {
        out.push(char::from_digit((value % 36) as u32, 36).unwrap_or('0'));
        value /= 36;
        if value == 0 {
            break;
        }
    }
    out.iter().rev().collect()
}

/// `custom-<base36 time><4 random>`.
pub fn new_id(now_ms: i64) -> String {
    let random = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    let tail: String = base36(random).chars().rev().take(4).collect();
    format!("custom-{}{tail}", base36(now_ms.max(0) as u64))
}

/// A custom copy of a built-in theme that keeps every role of both modes.
pub fn from_built_in(theme: &BuiltIn, name: &str, id: String) -> CustomTheme {
    CustomTheme {
        id,
        name: name.to_owned(),
        appearance: Appearance::Both,
        light: Some(seed_from_tokens(&theme.light)),
        dark: Some(seed_from_tokens(&theme.dark)),
        light_overrides: without_seeds(&theme.light),
        dark_overrides: without_seeds(&theme.dark),
    }
}

impl CustomTheme {
    fn stored(&self, mode: Mode) -> Option<&Tokens> {
        match mode {
            Mode::Light => self.light.as_ref(),
            Mode::Dark => self.dark.as_ref(),
        }
    }

    pub fn overrides(&self, mode: Mode) -> &Tokens {
        match mode {
            Mode::Light => &self.light_overrides,
            Mode::Dark => &self.dark_overrides,
        }
    }

    /// The seed of `mode`, else of the other mode, else the default theme's.
    pub fn seed(&self, mode: Mode) -> Tokens {
        let other = match mode {
            Mode::Light => Mode::Dark,
            Mode::Dark => Mode::Light,
        };
        self.stored(mode)
            .or_else(|| self.stored(other))
            .cloned()
            .unwrap_or_else(|| {
                let theme = find_built_in(default_id()).expect("the default theme exists");
                seed_from_tokens(match mode {
                    Mode::Light => &theme.light,
                    Mode::Dark => &theme.dark,
                })
            })
    }

    /// Every role, as the theme renders in `mode`.
    pub fn tokens(&self, mode: Mode) -> Tokens {
        let mut tokens = complete_tokens(&self.seed(mode), mode);
        tokens.extend(self.overrides(mode).clone());
        if let Some(background) = tokens.get("background").and_then(|v| resolve_hex(v)) {
            tokens.insert("bgHex".into(), background);
        }
        tokens
    }

    /// Changes one seed colour, dropping overrides tuned for the previous one.
    pub fn set_seed(&mut self, mode: Mode, role: &str, color: &str) {
        let mut seed = self.seed(mode);
        seed.insert(role.to_owned(), color.to_owned());
        let overrides = match mode {
            Mode::Light => {
                self.light = Some(seed);
                &mut self.light_overrides
            }
            Mode::Dark => {
                self.dark = Some(seed);
                &mut self.dark_overrides
            }
        };
        overrides.remove(role);
        for dependent in seed_dependents(role) {
            overrides.remove(*dependent);
        }
    }

    /// The stored form, keeping only the modes the appearance uses.
    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        out.insert("id".into(), self.id.clone().into());
        out.insert("name".into(), self.name.clone().into());
        out.insert("appearance".into(), self.appearance.name().into());
        let mut overrides = Map::new();
        for mode in [Mode::Light, Mode::Dark] {
            if !self.appearance.includes(mode) {
                continue;
            }
            if let Some(seed) = self.stored(mode) {
                out.insert(mode.name().into(), json!(seed));
            }
            let entries: Tokens = self
                .overrides(mode)
                .iter()
                .filter(|(role, _)| *role != "bgHex")
                .map(|(role, value)| (role.clone(), value.clone()))
                .collect();
            if !entries.is_empty() {
                overrides.insert(mode.name().into(), json!(entries));
            }
        }
        if !overrides.is_empty() {
            out.insert("overrides".into(), Value::Object(overrides));
        }
        Value::Object(out)
    }

    /// The exchange format, without the local id.
    pub fn export_json(&self) -> String {
        let mut value = self.to_value();
        if let Value::Object(map) = &mut value {
            map.remove("id");
            map.insert("version".into(), 1.into());
            map.insert("format".into(), "verre-theme".into());
        }
        serde_json::to_string_pretty(&value).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportError {
    Json,
    Shape,
    Version,
    Missing,
    /// Keys whose values are not safe colours.
    Invalid(Vec<String>),
}

const T3_KEYS: [(&str, &str); 42] = [
    ("canvas", "background"),
    ("background", "background"),
    ("sidebar", "sidebar"),
    ("surface", "card"),
    ("card", "card"),
    ("surfaceRaised", "surfaceRaised"),
    ("surfaceOverlay", "popover"),
    ("popover", "popover"),
    ("text", "foreground"),
    ("foreground", "foreground"),
    ("textMuted", "mutedForeground"),
    ("mutedForeground", "mutedForeground"),
    ("accent", "primary"),
    ("primary", "primary"),
    ("accentForeground", "primaryForeground"),
    ("primaryForeground", "primaryForeground"),
    ("secondary", "secondary"),
    ("secondaryForeground", "secondaryForeground"),
    ("muted", "muted"),
    ("hover", "accent"),
    ("border", "border"),
    ("input", "input"),
    ("ring", "ring"),
    ("focusRing", "ring"),
    ("messageSurface", "messageSurface"),
    ("messageForeground", "messageForeground"),
    ("messageText", "messageForeground"),
    ("codeBackground", "codeBackground"),
    ("sidebarForeground", "sidebarForeground"),
    ("sidebarMutedForeground", "sidebarMutedForeground"),
    ("sidebarRowHover", "sidebarRowHover"),
    ("sidebarRowActive", "sidebarRowActive"),
    ("sidebarBorder", "sidebarBorder"),
    ("danger", "error"),
    ("destructive", "error"),
    ("error", "error"),
    ("warning", "warning"),
    ("success", "success"),
    ("info", "info"),
    ("scrollbarThumb", "scrollbarThumb"),
    ("scrollbarThumbHover", "scrollbarThumbHover"),
    ("errorForeground", "errorForeground"),
];

fn read_colors(source: Option<&Value>, t3: bool, invalid: &mut Vec<String>) -> Tokens {
    let mut out = Tokens::new();
    let Some(entries) = source.and_then(Value::as_object) else {
        return out;
    };
    for (key, value) in entries {
        let role = t3
            .then(|| {
                T3_KEYS
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, role)| *role)
            })
            .flatten()
            .or_else(|| ROLES.iter().copied().find(|role| role == key));
        let Some(role) = role else { continue };
        match value.as_str().filter(|value| is_safe_color(value)) {
            Some(color) => {
                out.insert(role.to_owned(), color.trim().to_owned());
            }
            None => invalid.push(key.clone()),
        }
    }
    out
}

fn seed_from(tokens: &Tokens, mode: Mode) -> Option<Tokens> {
    if !tokens.contains_key("background") || !tokens.contains_key("foreground") {
        return None;
    }
    let mut base = tokens.clone();
    base.entry("primary".into()).or_insert_with(|| {
        match mode {
            Mode::Dark => "#6b8cff",
            Mode::Light => "#2563eb",
        }
        .into()
    });
    let full = complete_tokens(&base, mode);
    let keep = |role: &str, resolve: bool| {
        let value = full.get(role).cloned().unwrap_or_default();
        if resolve && value.starts_with("color-mix(") {
            resolve_hex(&value).unwrap_or(value)
        } else {
            value
        }
    };
    Some(
        [
            ("background", false),
            ("sidebar", true),
            ("primary", false),
            ("foreground", false),
            ("card", true),
            ("messageSurface", true),
        ]
        .into_iter()
        .map(|(role, resolve)| (role.to_owned(), keep(role, resolve)))
        .collect(),
    )
}

fn appearance_of(value: Option<&Value>, light: bool, dark: bool) -> Appearance {
    match value.and_then(Value::as_str).and_then(Appearance::parse) {
        Some(Appearance::Both) if !(light && dark) => {
            if light {
                Appearance::Light
            } else {
                Appearance::Dark
            }
        }
        Some(Appearance::Light) if !light => Appearance::Dark,
        Some(Appearance::Dark) if !dark => Appearance::Light,
        Some(appearance) => appearance,
        None if light && dark => Appearance::Both,
        None if dark => Appearance::Dark,
        None => Appearance::Light,
    }
}

fn theme_name(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(
            || "Imported theme".to_owned(),
            |name| name.chars().take(60).collect(),
        )
}

fn read_overrides(data: &Map<String, Value>, invalid: &mut Vec<String>) -> (Tokens, Tokens) {
    let overrides = data.get("overrides").and_then(Value::as_object);
    let mut read = |mode: Mode| {
        let mut tokens = read_colors(overrides.and_then(|o| o.get(mode.name())), false, invalid);
        tokens.remove("bgHex");
        tokens
    };
    (read(Mode::Light), read(Mode::Dark))
}

fn parse_verre(data: &Map<String, Value>, invalid: &mut Vec<String>) -> Option<CustomTheme> {
    let declared = data.get("appearance").and_then(Value::as_str);
    let mut seed = |key: &str, mode: Mode| {
        data.get(key)
            .filter(|v| v.is_object())
            .and_then(|v| seed_from(&read_colors(Some(v), false, invalid), mode))
    };
    let shared_mode = if declared == Some("dark") {
        Mode::Dark
    } else {
        Mode::Light
    };
    let shared = seed("seed", shared_mode);
    let mut light = seed("light", Mode::Light);
    let mut dark = seed("dark", Mode::Dark);
    if let Some(shared) = shared {
        if shared_mode == Mode::Dark {
            dark.get_or_insert(shared);
        } else {
            light.get_or_insert(shared);
        }
    }
    if light.is_none() && dark.is_none() {
        return None;
    }
    let (light_overrides, dark_overrides) = read_overrides(data, invalid);
    Some(CustomTheme {
        id: String::new(),
        name: theme_name(data.get("name")),
        appearance: appearance_of(data.get("appearance"), light.is_some(), dark.is_some()),
        light,
        dark,
        light_overrides,
        dark_overrides,
    })
}

fn parse_t3(data: &Map<String, Value>, invalid: &mut Vec<String>) -> Option<CustomTheme> {
    let base = read_colors(data.get("colors"), true, invalid);
    let variants = data.get("variants").and_then(Value::as_object);
    let declared = data.get("appearance").and_then(Value::as_str);
    let mut modes: [Option<Tokens>; 2] = [None, None];
    for (slot, mode) in modes.iter_mut().zip([Mode::Light, Mode::Dark]) {
        let entry = variants.and_then(|v| v.get(mode.name()));
        let colors = entry
            .and_then(|e| e.get("colors"))
            .filter(|c| c.is_object())
            .or(entry);
        let own = read_colors(colors, true, invalid);
        let base_applies = declared == Some(mode.name())
            || matches!(declared, Some("both" | "system") | None)
            || !own.is_empty();
        let merged = if own.contains_key("background") {
            own
        } else {
            let mut merged = if base_applies {
                base.clone()
            } else {
                Tokens::new()
            };
            merged.extend(own);
            merged
        };
        if merged.contains_key("background") && merged.contains_key("foreground") {
            *slot = Some(merged);
        }
    }
    let has_variant = |mode: Mode| variants.is_some_and(|v| v.contains_key(mode.name()));
    let [mut light, mut dark] = modes;
    if declared == Some("light") && !has_variant(Mode::Dark) {
        dark = None;
    }
    if declared == Some("dark") && !has_variant(Mode::Light) {
        light = None;
    }
    if declared.is_none()
        && !has_variant(Mode::Light)
        && !has_variant(Mode::Dark)
        && light.is_some()
        && dark.is_some()
    {
        let background = light
            .as_ref()
            .and_then(|t| t.get("background"))
            .and_then(|v| resolve_hex(v))
            .and_then(|hex| luminance(&hex));
        if background.is_some_and(|l| l < 0.2) {
            light = None;
        } else {
            dark = None;
        }
    }
    let light_seed = light.as_ref().and_then(|t| seed_from(t, Mode::Light));
    let dark_seed = dark.as_ref().and_then(|t| seed_from(t, Mode::Dark));
    if light_seed.is_none() && dark_seed.is_none() {
        return None;
    }
    let overrides = |tokens: &Option<Tokens>, seeded: bool| {
        tokens
            .as_ref()
            .filter(|_| seeded)
            .map(without_seeds)
            .unwrap_or_default()
    };
    Some(CustomTheme {
        id: String::new(),
        name: theme_name(data.get("name")),
        appearance: appearance_of(
            data.get("appearance"),
            light_seed.is_some(),
            dark_seed.is_some(),
        ),
        light_overrides: overrides(&light, light_seed.is_some()),
        dark_overrides: overrides(&dark, dark_seed.is_some()),
        light: light_seed,
        dark: dark_seed,
    })
}

/// Parses Verre theme JSON or a T3 Code ThemeFile v1; raw `css` is ignored. Also names the
/// values that are no colours and were left to defaults.
pub fn parse_json(raw: &str, id: String) -> Result<(CustomTheme, Vec<String>), ImportError> {
    let data: Value = serde_json::from_str(raw).map_err(|_| ImportError::Json)?;
    let Value::Object(data) = data else {
        return Err(ImportError::Shape);
    };
    if data.get("version").is_some_and(|v| v.as_f64() != Some(1.)) {
        return Err(ImportError::Version);
    }
    let mut invalid = Vec::new();
    let parsed = if data.contains_key("colors") || data.contains_key("variants") {
        parse_t3(&data, &mut invalid)
    } else {
        parse_verre(&data, &mut invalid)
    };
    let mut named: Vec<String> = Vec::new();
    for key in invalid {
        if !named.contains(&key) && named.len() < 6 {
            named.push(key);
        }
    }
    match parsed {
        Some(theme) => Ok((CustomTheme { id, ..theme }, named)),
        None if !named.is_empty() => Err(ImportError::Invalid(named)),
        None => Err(ImportError::Missing),
    }
}

/// A stored theme with everything that is not a safe colour dropped.
pub fn sanitize(value: &Value) -> Option<CustomTheme> {
    let data = value.as_object()?;
    let id = data.get("id")?.as_str().filter(|id| !id.is_empty())?;
    let mut invalid = Vec::new();
    let mut seed = |mode: Mode| {
        data.get(mode.name())
            .filter(|v| v.is_object())
            .and_then(|v| seed_from(&read_colors(Some(v), false, &mut invalid), mode))
    };
    let light = seed(Mode::Light);
    let dark = seed(Mode::Dark);
    if light.is_none() && dark.is_none() {
        return None;
    }
    let (light_overrides, dark_overrides) = read_overrides(data, &mut invalid);
    Some(CustomTheme {
        id: id.to_owned(),
        name: theme_name(data.get("name")),
        appearance: appearance_of(data.get("appearance"), light.is_some(), dark.is_some()),
        light,
        dark,
        light_overrides,
        dark_overrides,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_must_be_plain_colours() {
        for safe in [
            "#fff",
            "#2563eb",
            "rgb(1 2 3)",
            "hsl(200 50% 40%)",
            "tomato",
        ] {
            assert!(is_safe_color(safe), "{safe}");
        }
        for unsafe_value in [
            "var(--x)",
            "url(http://x)",
            "red; background: blue",
            "calc (1px)",
            "nonsense",
            "",
        ] {
            assert!(!is_safe_color(unsafe_value), "{unsafe_value}");
        }
        assert_eq!(resolve_hex("hsl(0 100% 50%)").as_deref(), Some("#ff0000"));
        assert_eq!(resolve_hex("#00000080").as_deref(), Some("#7f7f7f"));
        let ratio = contrast_ratio("#000000", "#ffffff").unwrap();
        assert!((ratio - 21.).abs() < 0.01);
    }

    #[test]
    fn a_built_in_copy_keeps_its_look_and_round_trips() {
        let theme = find_built_in(default_id()).unwrap();
        let copy = from_built_in(theme, "Mine", new_id(1_000));
        assert!(copy.id.starts_with("custom-"));
        let tokens = copy.tokens(Mode::Dark);
        assert_eq!(tokens.get("border"), theme.dark.get("border"));

        let (imported, _) = parse_json(&copy.export_json(), "custom-x".into()).unwrap();
        assert_eq!(imported.name, "Mine");
        assert_eq!(imported.appearance, Appearance::Both);
        assert_eq!(imported.overrides(Mode::Light), copy.overrides(Mode::Light));
        assert_eq!(sanitize(&copy.to_value()).map(|t| t.id), Some(copy.id));
    }

    #[test]
    fn changing_a_seed_drops_the_colours_derived_from_it() {
        let theme = find_built_in(default_id()).unwrap();
        let mut copy = from_built_in(theme, "Mine", "custom-1".into());
        assert!(copy.overrides(Mode::Light).contains_key("border"));
        copy.set_seed(Mode::Light, "foreground", "#123456");
        assert!(!copy.overrides(Mode::Light).contains_key("border"));
        assert!(copy.overrides(Mode::Dark).contains_key("border"));
    }

    #[test]
    fn t3_files_import_and_bad_files_say_why() {
        let t3 = r##"{"name":"Nord","colors":{"canvas":"#2e3440","text":"#eceff4","accent":"#88c0d0"}}"##;
        let (theme, _) = parse_json(t3, "custom-2".into()).unwrap();
        assert_eq!(theme.appearance, Appearance::Dark);
        assert_eq!(
            theme.seed(Mode::Dark).get("primary").map(String::as_str),
            Some("#88c0d0")
        );
        let error = |raw: &str| parse_json(raw, String::new()).unwrap_err();
        assert_eq!(error("{"), ImportError::Json);
        assert_eq!(error("[]"), ImportError::Shape);
        assert_eq!(error(r#"{"version":2}"#), ImportError::Version);
        assert_eq!(error(r#"{"name":"x"}"#), ImportError::Missing);
        assert_eq!(
            error(r#"{"light":{"background":"url(x)"}}"#),
            ImportError::Invalid(vec!["background".into()])
        );
    }

    #[test]
    fn names_left_out_colours_and_hard_to_read_text() {
        let import = |colors: &str| {
            let raw = format!(r#"{{"version":1,"name":"x","colors":{colors}}}"#);
            parse_json(&raw, "custom-t".into()).unwrap()
        };
        let (_, ignored) =
            import(r##"{"canvas":"#ffffff","text":"#111111","sidebar":"not-a-colour"}"##);
        assert_eq!(ignored, ["sidebar"]);
        let (theme, ignored) = import(r##"{"canvas":"#ffffff","text":"#111111"}"##);
        assert!(ignored.is_empty());
        assert_eq!(low_contrast_ratio(&theme.tokens(Mode::Light)), None);
        let (pale, _) = import(r##"{"canvas":"#ffffff","text":"#eeeeee"}"##);
        assert!(low_contrast_ratio(&pale.tokens(Mode::Light)).unwrap() < 1.5);
    }
}

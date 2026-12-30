//! Port of `apps/web/src/state/prefs.ts`. Preferences stay the JSON object the web client writes,
//! so keys this client does not know survive a save.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};
use verre_proto::{ConfigCategory, ConfigOption, ThreadSource};

pub type Prefs = Map<String, Value>;

pub const LOCALES: [&str; 8] = ["en", "zh", "zh-Hant", "ja", "ko", "es", "de", "fr"];
pub const LOCALE_LABELS: [&str; 8] = [
    "English",
    "简体中文",
    "繁體中文",
    "日本語",
    "한국어",
    "Español",
    "Deutsch",
    "Français",
];

pub const SIDEBAR_MIN: f64 = 200.0;
pub const SIDEBAR_MAX: f64 = 420.0;
pub const SIDEBAR_DEFAULT: f64 = 256.0;
pub const DRAWER_MIN: f64 = 340.0;
/// The drawer never takes more than this share of the window.
const DRAWER_SHARE: f64 = 0.72;
/// The conversation beside the drawer stays at least this wide.
const CONVERSATION_MIN: f64 = 360.0;

/// The widest the drawer may be beside the conversation, or `None` when it has to cover it.
pub fn docked_drawer(viewport: f64, sidebar: f64) -> Option<f64> {
    let room = (viewport * DRAWER_SHARE)
        .floor()
        .min(viewport - sidebar - CONVERSATION_MIN);
    (room >= DRAWER_MIN).then_some(room)
}
pub const DRAWER_MAX: f64 = 960.0;
pub const DRAWER_DEFAULT: f64 = 480.0;
pub const ZOOM_MIN: f64 = 0.8;
pub const ZOOM_MAX: f64 = 1.5;
pub const MIN_CHAT_FONT_SIZE: f64 = 11.0;
pub const MAX_CHAT_FONT_SIZE: f64 = 24.0;

/// Keys that describe the threads, projects and agents of one host. The rest describes this
/// device and is the same whichever host the window shows.
pub const HOST_KEYS: [&str; 7] = [
    "agentOptions",
    "filters",
    "lastAgent",
    "lastProject",
    "projectExpanded",
    "sidebarGroupsOpen",
    "unreadCompleted",
];

/// The parts of the preferences the serving core and the shown host each keep.
pub fn split(prefs: &Prefs) -> (Prefs, Prefs) {
    let mut device = Prefs::new();
    let mut host = Prefs::new();
    for (key, value) in prefs {
        if HOST_KEYS.contains(&key.as_str()) {
            host.insert(key.clone(), value.clone());
        } else {
            device.insert(key.clone(), value.clone());
        }
    }
    (device, host)
}

pub fn normalize_locale(value: &str) -> Option<&'static str> {
    let cleaned = value
        .trim()
        .split(['.', '@'])
        .next()?
        .to_lowercase()
        .replace('_', "-");
    let mut parts = cleaned.split('-').filter(|part| !part.is_empty());
    let base = parts.next()?;
    if base == "zh" {
        for sub in parts {
            if sub.len() == 1 {
                break;
            }
            if matches!(sub, "hant" | "tw" | "hk" | "mo") {
                return Some("zh-Hant");
            }
            if matches!(sub, "hans" | "cn" | "sg") {
                return Some("zh");
            }
        }
        return Some("zh");
    }
    LOCALES
        .into_iter()
        .find(|locale| *locale == base && *locale != "zh-Hant")
}

/// The language to show: the saved choice, else the first system language Verre speaks.
pub fn resolved_language(pref: &str, system: &[String]) -> &'static str {
    if pref != "system" {
        return normalize_locale(pref).unwrap_or("en");
    }
    system
        .iter()
        .find_map(|tag| normalize_locale(tag))
        .unwrap_or("en")
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Filters {
    pub agent_ids: Vec<String>,
    pub sources: Vec<ThreadSource>,
    pub show_archived: bool,
    pub show_hidden: bool,
    pub show_internal: bool,
}

pub const THREAD_SOURCES: [ThreadSource; 7] = [
    ThreadSource::Verre,
    ThreadSource::Desktop,
    ThreadSource::Cli,
    ThreadSource::Exec,
    ThreadSource::Ide,
    ThreadSource::Cloud,
    ThreadSource::Unknown,
];

pub fn source_name(source: ThreadSource) -> &'static str {
    match source {
        ThreadSource::Verre => "verre",
        ThreadSource::Desktop => "desktop",
        ThreadSource::Cli => "cli",
        ThreadSource::Exec => "exec",
        ThreadSource::Ide => "ide",
        ThreadSource::Cloud => "cloud",
        ThreadSource::Unknown => "unknown",
    }
}

impl Filters {
    pub fn parse(value: Option<&Value>) -> Self {
        let Some(filters) = value.and_then(Value::as_object) else {
            return Self::default();
        };
        let mut agent_ids = Vec::new();
        for id in filters
            .get("agentIds")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !id.trim().is_empty() && !agent_ids.iter().any(|known| known == id) {
                agent_ids.push(id.to_owned());
            }
        }
        let chosen: Vec<&str> = filters
            .get("sources")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let flag = |key: &str| filters.get(key) == Some(&Value::Bool(true));
        Self {
            agent_ids,
            sources: THREAD_SOURCES
                .into_iter()
                .filter(|source| chosen.contains(&source_name(*source)))
                .collect(),
            show_archived: flag("showArchived"),
            show_hidden: flag("showHidden"),
            show_internal: flag("showInternal"),
        }
    }

    pub fn to_value(&self) -> Value {
        json!({
            "agentIds": self.agent_ids,
            "sources": self.sources.iter().map(|source| source_name(*source)).collect::<Vec<_>>(),
            "showArchived": self.show_archived,
            "showHidden": self.show_hidden,
            "showInternal": self.show_internal,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemePref {
    Light,
    Dark,
    #[default]
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarScope {
    #[default]
    All,
    Verre,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarOrder {
    #[default]
    Projects,
    QuickChats,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FontStyle {
    #[default]
    Sans,
    Serif,
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChatWidth {
    #[default]
    Standard,
    Wide,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SendKey {
    #[default]
    Enter,
    ModEnterMultiline,
    ModEnter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BypassScope {
    #[default]
    Project,
    Global,
}

pub const FONT_SCALES: [(&str, f64); 4] = [
    ("compact", 13.0),
    ("default", 14.0),
    ("large", 15.5),
    ("xlarge", 17.0),
];

pub fn clamp_chat_font_size(value: f64) -> Option<f64> {
    value
        .is_finite()
        .then(|| (value.clamp(MIN_CHAT_FONT_SIZE, MAX_CHAT_FONT_SIZE) * 10.0).round() / 10.0)
}

pub fn font_scale_for_size(px: f64) -> Option<&'static str> {
    FONT_SCALES
        .into_iter()
        .find(|(_, size)| (size - px).abs() < 0.05)
        .map(|(name, _)| name)
}

pub fn clamp_sidebar_width(width: f64) -> f64 {
    width.clamp(SIDEBAR_MIN, SIDEBAR_MAX).round()
}

pub fn clamp_drawer_width(width: f64) -> f64 {
    width.clamp(DRAWER_MIN, DRAWER_MAX).round()
}

pub fn clamp_zoom(zoom: f64) -> f64 {
    if !zoom.is_finite() {
        return 1.0;
    }
    (zoom.clamp(ZOOM_MIN, ZOOM_MAX) * 100.0).round() / 100.0
}

/// The typed view of the preferences, with the web client's defaults.
#[derive(Debug, Clone, PartialEq)]
pub struct Ui {
    pub theme: ThemePref,
    pub language: String,
    pub sidebar_activity_days: u32,
    pub hide_disabled_agent_history: bool,
    pub sidebar_collapsed: bool,
    pub sidebar_scope: SidebarScope,
    pub sidebar_order: SidebarOrder,
    pub sidebar_groups_open: BTreeMap<String, bool>,
    pub project_expanded: BTreeMap<String, bool>,
    pub sidebar_width: f64,
    pub drawer_width: f64,
    pub ui_zoom: f64,
    pub theme_id: String,
    pub custom_themes: Vec<Value>,
    pub font_style: FontStyle,
    pub chat_font_size: f64,
    pub font_sans: String,
    pub font_mono: String,
    pub code_wrap: bool,
    pub chat_width: ChatWidth,
    pub paper_grain: bool,
    pub bypass_memory_scope: BypassScope,
    pub composer_show_limits: bool,
    pub composer_show_context: bool,
    pub usage_shows_used: bool,
    pub keybindings: BTreeMap<String, String>,
    pub send_key: SendKey,
    pub last_agent: Option<String>,
    pub last_project: Option<String>,
}

fn flags(value: Option<&Value>) -> BTreeMap<String, bool> {
    value
        .and_then(Value::as_object)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|(key, flag)| Some((key.clone(), flag.as_bool()?)))
                .collect()
        })
        .unwrap_or_default()
}

impl Ui {
    pub fn parse(prefs: &Prefs) -> Self {
        let text = |key: &str| prefs.get(key).and_then(Value::as_str);
        let number = |key: &str| prefs.get(key).and_then(Value::as_f64);
        let boolean = |key: &str| prefs.get(key).and_then(Value::as_bool);
        let scale_px = FONT_SCALES
            .into_iter()
            .find(|(name, _)| Some(*name) == text("fontScale"))
            .map_or(14.0, |(_, px)| px);
        let limited = |key: &str| text(key).unwrap_or_default().chars().take(200).collect();
        Self {
            theme: match text("theme") {
                Some("light") => ThemePref::Light,
                Some("dark") => ThemePref::Dark,
                _ => ThemePref::System,
            },
            language: match text("language") {
                Some(value) if value.trim().eq_ignore_ascii_case("system") => "system".into(),
                Some(value) => normalize_locale(value).unwrap_or("system").into(),
                None => "system".into(),
            },
            sidebar_activity_days: number("sidebarActivityDays")
                .filter(|days| days.is_finite() && *days >= 0.0)
                .map_or(14, |days| days.round() as u32),
            hide_disabled_agent_history: boolean("hideDisabledAgentHistory").unwrap_or(true),
            sidebar_collapsed: boolean("sidebarCollapsed").unwrap_or(false),
            sidebar_scope: if text("sidebarScope") == Some("verre") {
                SidebarScope::Verre
            } else {
                SidebarScope::All
            },
            sidebar_order: if text("sidebarOrder") == Some("quickChats") {
                SidebarOrder::QuickChats
            } else {
                SidebarOrder::Projects
            },
            sidebar_groups_open: flags(prefs.get("sidebarGroupsOpen")),
            project_expanded: flags(prefs.get("projectExpanded")),
            sidebar_width: clamp_sidebar_width(number("sidebarWidth").unwrap_or(SIDEBAR_DEFAULT)),
            drawer_width: clamp_drawer_width(number("drawerWidth").unwrap_or(DRAWER_DEFAULT)),
            ui_zoom: clamp_zoom(number("uiZoom").unwrap_or(1.0)),
            theme_id: text("themeId")
                .filter(|id| !id.is_empty())
                .unwrap_or("default")
                .into(),
            custom_themes: prefs
                .get("customThemes")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            font_style: match text("fontStyle") {
                Some("serif") => FontStyle::Serif,
                Some("mono") => FontStyle::Mono,
                _ => FontStyle::Sans,
            },
            chat_font_size: number("chatFontSize")
                .and_then(clamp_chat_font_size)
                .unwrap_or(scale_px),
            font_sans: limited("fontSans"),
            font_mono: limited("fontMono"),
            code_wrap: boolean("codeWrap") != Some(false),
            chat_width: match text("chatWidth") {
                Some("wide") => ChatWidth::Wide,
                Some("full") => ChatWidth::Full,
                _ => ChatWidth::Standard,
            },
            paper_grain: boolean("paperGrain") == Some(true),
            bypass_memory_scope: if text("bypassMemoryScope") == Some("global") {
                BypassScope::Global
            } else {
                BypassScope::Project
            },
            composer_show_limits: boolean("composerShowLimits") != Some(false),
            composer_show_context: boolean("composerShowContext") != Some(false),
            usage_shows_used: text("usageDisplay") == Some("used"),
            keybindings: prefs
                .get("keybindings")
                .and_then(Value::as_object)
                .map(|entries| {
                    entries
                        .iter()
                        .filter_map(|(id, shortcut)| {
                            let shortcut = shortcut.as_str()?;
                            (shortcut.len() <= 64).then(|| (id.clone(), shortcut.to_owned()))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            send_key: match text("sendKey") {
                Some("mod-enter-multiline") => SendKey::ModEnterMultiline,
                Some("mod-enter") => SendKey::ModEnter,
                _ => SendKey::Enter,
            },
            last_agent: text("lastAgent").map(str::to_owned),
            last_project: text("lastProject").map(str::to_owned),
        }
    }
}

/// Unread marks, sanitised to the flags that are set.
pub fn unread(prefs: &Prefs) -> BTreeMap<String, bool> {
    prefs
        .get("unreadCompleted")
        .and_then(Value::as_object)
        .map(|entries| {
            entries
                .iter()
                .filter(|(key, flag)| !key.is_empty() && **flag == Value::Bool(true))
                .map(|(key, _)| (key.clone(), true))
                .collect()
        })
        .unwrap_or_default()
}

fn project_key(cwd: Option<&str>) -> Option<String> {
    let cwd = cwd.filter(|cwd| !cwd.is_empty())?;
    let cwd = cwd.strip_prefix("\\\\?\\").unwrap_or(cwd);
    Some(cwd.trim_end_matches(['\\', '/']).to_lowercase())
}

fn lookup<'a>(value: Option<&'a Value>, path: &[&str]) -> Option<&'a str> {
    path.iter()
        .try_fold(value?, |value, key| value.get(*key))?
        .as_str()
}

/// Resolves remembered overrides for an agent against its currently reported options.
pub fn saved_agent_options(
    prefs: &Prefs,
    agent_id: &str,
    cwd: Option<&str>,
    options: &[ConfigOption],
    scope: BypassScope,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(memory) = prefs.get("agentOptions").and_then(|all| all.get(agent_id)) else {
        return out;
    };
    let valid = |option: &ConfigOption, value: &str| {
        !value.is_empty() && option.choices.iter().any(|choice| choice.value == value)
    };
    let model = options
        .iter()
        .find(|option| option.category == ConfigCategory::Model);
    let mut active_model = model
        .map(|option| option.current_value.clone())
        .unwrap_or_default();
    if let Some(option) = model {
        let saved = lookup(Some(memory), &["model"])
            .or_else(|| lookup(Some(memory), &["options", &option.id]));
        if let Some(saved) = saved.filter(|saved| valid(option, saved)) {
            if saved != option.current_value {
                out.insert(option.id.clone(), saved.to_owned());
                active_model = saved.to_owned();
            }
        }
    }
    let project = project_key(cwd);
    for option in options {
        if option.category == ConfigCategory::Model {
            continue;
        }
        let mut candidate = None;
        if option.category == ConfigCategory::ThoughtLevel && !active_model.is_empty() {
            candidate = lookup(Some(memory), &["byModel", &active_model, &option.id]);
        }
        if candidate.is_none_or(str::is_empty) {
            let danger = match (scope, &project) {
                (BypassScope::Global, _) => lookup(Some(memory), &["danger", &option.id]),
                (BypassScope::Project, Some(project)) => {
                    lookup(Some(memory), &["dangerByProject", project, &option.id])
                }
                (BypassScope::Project, None) => None,
            };
            candidate = danger.or_else(|| lookup(Some(memory), &["options", &option.id]));
        }
        let Some(candidate) = candidate.filter(|value| valid(option, value)) else {
            continue;
        };
        if candidate == option.current_value {
            continue;
        }
        let danger = option
            .choices
            .iter()
            .any(|choice| choice.value == candidate && choice.danger);
        if danger && scope == BypassScope::Project && project.is_none() {
            continue;
        }
        out.insert(option.id.clone(), candidate.to_owned());
    }
    out
}

fn object(value: Option<&Value>) -> Map<String, Value> {
    value
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn set_or_remove(map: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    match value {
        Some(value) => {
            map.insert(key.to_owned(), value.into());
        }
        None => {
            map.shift_remove(key);
        }
    }
}

fn edit_nested(
    parent: &mut Map<String, Value>,
    key: &str,
    edit: impl FnOnce(&mut Map<String, Value>),
) {
    let mut inner = object(parent.get(key));
    edit(&mut inner);
    if inner.is_empty() {
        parent.shift_remove(key);
    } else {
        parent.insert(key.to_owned(), Value::Object(inner));
    }
}

pub struct OptionChange<'a> {
    pub agent_id: &'a str,
    pub cwd: Option<&'a str>,
    pub option: &'a ConfigOption,
    pub value: &'a str,
    pub default_value: Option<&'a str>,
    pub active_model: Option<&'a str>,
    pub scope: BypassScope,
}

/// The new `agentOptions` after the user chose an option (or restored the agent's default).
pub fn remember_agent_option(prefs: &Prefs, change: OptionChange<'_>) -> Value {
    let mut all = object(prefs.get("agentOptions"));
    let previous = object(all.get(change.agent_id));
    let mut next = Map::new();
    if let Some(model) = previous.get("model") {
        next.insert("model".into(), model.clone());
    }
    for key in ["options", "byModel", "danger", "dangerByProject"] {
        next.insert(key.into(), Value::Object(object(previous.get(key))));
    }
    let option_id = change.option.id.as_str();
    let is_default = change.default_value == Some(change.value);
    let chosen = (!is_default).then_some(change.value);
    if change.option.category == ConfigCategory::Model {
        set_or_remove(&mut next, "model", chosen);
    }
    let danger = change
        .option
        .choices
        .iter()
        .any(|choice| choice.value == change.value && choice.danger);
    let project = project_key(change.cwd);
    let nested = |next: &mut Map<String, Value>, key: &str| object(next.get(key));
    let put = |next: &mut Map<String, Value>, key: &str, value: Map<String, Value>| {
        next.insert(key.into(), Value::Object(value));
    };

    let thought_model = change
        .active_model
        .filter(|model| !model.is_empty())
        .filter(|_| change.option.category == ConfigCategory::ThoughtLevel);
    if let Some(model) = thought_model {
        let mut by_model = nested(&mut next, "byModel");
        edit_nested(&mut by_model, model, |map| {
            set_or_remove(map, option_id, chosen)
        });
        put(&mut next, "byModel", by_model);
    } else if danger {
        let mut options = nested(&mut next, "options");
        options.shift_remove(option_id);
        put(&mut next, "options", options);
        if change.scope == BypassScope::Global {
            let mut global = nested(&mut next, "danger");
            set_or_remove(&mut global, option_id, chosen);
            put(&mut next, "danger", global);
        } else if let Some(project) = &project {
            let mut projects = nested(&mut next, "dangerByProject");
            edit_nested(&mut projects, project, |map| {
                set_or_remove(map, option_id, chosen)
            });
            put(&mut next, "dangerByProject", projects);
        }
    } else {
        // Switching away from a danger mode clears any stored danger override for this option.
        let mut global = nested(&mut next, "danger");
        global.shift_remove(option_id);
        put(&mut next, "danger", global);
        if let Some(project) = &project {
            let mut projects = nested(&mut next, "dangerByProject");
            if projects.contains_key(project) {
                edit_nested(&mut projects, project, |map| {
                    map.shift_remove(option_id);
                });
                put(&mut next, "dangerByProject", projects);
            }
        }
        let mut options = nested(&mut next, "options");
        set_or_remove(&mut options, option_id, chosen);
        put(&mut next, "options", options);
    }
    all.insert(change.agent_id.to_owned(), Value::Object(next));
    Value::Object(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use verre_proto::ConfigChoice;

    fn choice(value: &str, danger: bool) -> ConfigChoice {
        ConfigChoice {
            value: value.into(),
            name: value.into(),
            description: None,
            group: None,
            danger,
        }
    }

    fn option(id: &str, category: ConfigCategory, values: &[(&str, bool)]) -> ConfigOption {
        ConfigOption {
            id: id.into(),
            name: id.into(),
            description: None,
            category,
            current_value: values[0].0.into(),
            choices: values.iter().map(|(v, d)| choice(v, *d)).collect(),
        }
    }

    #[test]
    fn locales_follow_the_web_rules() {
        assert_eq!(normalize_locale("zh_TW.UTF-8"), Some("zh-Hant"));
        assert_eq!(normalize_locale("zh-Hans-HK"), Some("zh"));
        assert_eq!(normalize_locale("de-AT"), Some("de"));
        assert_eq!(normalize_locale("pt-BR"), None);
        assert_eq!(
            resolved_language("system", &["pt".into(), "ja-JP".into()]),
            "ja"
        );
    }

    #[test]
    fn the_drawer_covers_the_page_when_the_conversation_would_be_squeezed() {
        assert_eq!(docked_drawer(768., 256.), None);
        assert_eq!(docked_drawer(1024., 256.), Some(408.));
        assert_eq!(docked_drawer(1024., 0.), Some(664.));
        assert_eq!(docked_drawer(2000., 256.), Some(1384.));
    }

    #[test]
    fn unknown_keys_survive_and_defaults_match() {
        let prefs: Prefs = serde_json::from_value(serde_json::json!({
            "chatFontSize": 15.5, "somethingNew": {"a": 1}, "codeWrap": false,
            "filters": {"sources": ["cli", "bogus"], "showArchived": "yes", "agentIds": ["a", "a", " "]}
        }))
        .unwrap();
        let ui = Ui::parse(&prefs);
        assert_eq!(ui.chat_font_size, 15.5);
        assert!(!ui.code_wrap);
        assert_eq!(ui.sidebar_activity_days, 14);
        let filters = Filters::parse(prefs.get("filters"));
        assert_eq!(filters.sources, [ThreadSource::Cli]);
        assert_eq!(filters.agent_ids, ["a"]);
        assert!(!filters.show_archived);
        let (device, host) = split(&prefs);
        assert!(device.contains_key("somethingNew") && host.contains_key("filters"));
    }

    #[test]
    fn remembers_options_per_model_and_dangerous_ones_per_project() {
        let model = option(
            "model",
            ConfigCategory::Model,
            &[("m1", false), ("m2", false)],
        );
        let mode = option(
            "mode",
            ConfigCategory::Mode,
            &[("ask", false), ("yolo", true)],
        );
        let mut prefs = Prefs::new();
        let change = |option, value, cwd| OptionChange {
            agent_id: "a",
            cwd,
            option,
            value,
            default_value: Some("ask"),
            active_model: Some("m1"),
            scope: BypassScope::Project,
        };
        let saved = remember_agent_option(&prefs, change(&mode, "yolo", Some(r"D:\P\")));
        prefs.insert("agentOptions".into(), saved);
        let all = [model, mode.clone()];
        let in_project =
            saved_agent_options(&prefs, "a", Some("d:\\p"), &all, BypassScope::Project);
        assert_eq!(in_project.get("mode").map(String::as_str), Some("yolo"));
        assert!(
            saved_agent_options(&prefs, "a", Some("e:\\q"), &all, BypassScope::Project).is_empty()
        );
        let saved = remember_agent_option(&prefs, change(&mode, "ask", Some(r"D:\P")));
        prefs.insert("agentOptions".into(), saved);
        assert!(
            saved_agent_options(&prefs, "a", Some("d:\\p"), &all, BypassScope::Project).is_empty()
        );
    }
}

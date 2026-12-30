//! Composer rules: option labels and danger detection (`optionChoices.ts`), slash commands
//! (`slashCommand.ts`, `Composer.tsx`), mention triggers and the send key.

use std::{
    collections::{BTreeSet, HashMap},
    sync::OnceLock,
};

use verre_proto::{
    ConfigCategory, ConfigChoice, ConfigOption, MentionKind, MentionTarget, SlashCommand,
};

use crate::{i18n, prefs::SendKey};

const DANGER_TERMS: [&str; 15] = [
    "bypass",
    "yolo",
    "danger",
    "full-access",
    "full_access",
    "full access",
    "unrestricted",
    "autonomous",
    "dontask",
    "dont-ask",
    "skip-permissions",
    "skip_permissions",
    "trust-all",
    "allow-all",
    "turbo",
];

/// Next to the message box "True" says nothing; the name of the switch does.
pub fn is_switch(option: &ConfigOption) -> bool {
    let on_off = |choice: &ConfigChoice| matches!(choice.value.as_str(), "true" | "false");
    option.choices.iter().all(on_off)
}

/// Mirrors the core's danger rules so a mode that relaxes safeguards is flagged even when an
/// agent did not mark it.
pub fn is_danger(option: &ConfigOption, choice: &ConfigChoice) -> bool {
    if choice.danger {
        return true;
    }
    let key = format!("{} {}", option.id, option.name).to_lowercase();
    // A switch named after what it lifts, such as "Auto-approve all tools".
    let lifts = [
        "auto-approve",
        "auto_approve",
        "auto approve",
        "autoapprove",
        "allow-all",
        "allow_all",
        "allow all",
        "skip-perm",
        "skip_perm",
        "skip perm",
        "bypass",
        "yolo",
    ]
    .iter()
    .any(|word| key.contains(word));
    let governs = lifts
        || option.category == ConfigCategory::Mode
        || [
            "mode",
            "perm",
            "approval",
            "sandbox",
            "autopilot",
            "trust",
            "safety",
            "policy",
        ]
        .iter()
        .any(|word| key.contains(word));
    if !governs {
        return false;
    }
    let texts = [&choice.value, &choice.name].map(|text| text.trim().to_lowercase());
    if key.contains("approval") && texts[0] == "never" {
        return true;
    }
    if (lifts || key.contains("autopilot"))
        && texts
            .iter()
            .any(|text| matches!(text.as_str(), "on" | "true" | "enabled" | "always"))
    {
        return true;
    }
    texts
        .iter()
        .any(|text| DANGER_TERMS.iter().any(|term| text.contains(term)))
}

/// Some agents report a choice only by its id ("acceptEdits"). Show that id as words.
fn readable(name: &str, value: &str) -> String {
    match (name, value) {
        ("true", "true") => return "On".to_owned(),
        ("false", "false") => return "Off".to_owned(),
        _ => {}
    }
    let id = name == value
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !id {
        return name.to_owned();
    }
    let mut words = String::new();
    let mut previous: Option<char> = None;
    for c in name.chars() {
        if c.is_ascii_uppercase()
            && previous.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
        {
            words.push(' ');
        }
        if c == '_' || c == '-' {
            if !words.ends_with(' ') {
                words.push(' ');
            }
        } else {
            words.push(c);
        }
        previous = Some(c);
    }
    let words = words.to_lowercase();
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => words,
    }
}

fn plain(text: &str) -> String {
    text.to_lowercase()
        .replace(['\'', '’'], "")
        .split(|c: char| c == '-' || c == '_' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Settings arrive named in English. Common wording is shown in the user's language.
pub fn option_text(locale: &str, text: &str) -> String {
    static KNOWN: OnceLock<HashMap<String, String>> = OnceLock::new();
    let known = KNOWN.get_or_init(|| {
        i18n::keys()
            .filter(|key| key.starts_with("option."))
            .map(|key| (plain(i18n::lookup("en", key)), key.to_owned()))
            .collect()
    });
    let translated = known
        .get(&plain(text))
        .map_or(text, |key| i18n::lookup(locale, key));
    if translated.to_lowercase() == text.to_lowercase() {
        text.to_owned()
    } else {
        translated.to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub value: String,
    pub label: String,
    pub description: Option<String>,
    pub section: String,
    pub danger: bool,
}

/// Choices as shown; a shared " · Provider" suffix becomes a group.
pub fn choices(option: &ConfigOption, locale: &str) -> Vec<Choice> {
    let suffix = |name: &str| {
        name.rfind(" · ")
            .filter(|&at| at + " · ".len() < name.len() && !name[at + " · ".len()..].contains('·'))
    };
    let suffixed =
        option.choices.len() > 1 && option.choices.iter().all(|c| suffix(&c.name).is_some());
    let text = |value: &str| {
        if option.category == ConfigCategory::Model {
            value.to_owned()
        } else {
            option_text(locale, value)
        }
    };
    option
        .choices
        .iter()
        .map(|choice| {
            let description = choice
                .description
                .as_deref()
                .filter(|d| !d.is_empty())
                .map(text);
            let danger = is_danger(option, choice);
            let (label, section) = match (&choice.group, suffix(&choice.name).filter(|_| suffixed))
            {
                (None, Some(at)) => (
                    text(&choice.name[..at]),
                    choice.name[at + " · ".len()..].to_owned(),
                ),
                (group, _) => (
                    text(&readable(&choice.name, &choice.value)),
                    group.clone().unwrap_or_default(),
                ),
            };
            Choice {
                value: choice.value.clone(),
                label,
                description,
                section,
                danger,
            }
        })
        .collect()
}

/// The name of a value an agent recorded, which its current choices may no longer list.
pub fn recorded_label(option: Option<&ConfigOption>, value: &str, locale: &str) -> String {
    if let Some(known) = option.and_then(|option| {
        choices(option, locale)
            .into_iter()
            .find(|choice| choice.value == value)
    }) {
        return known.label;
    }
    let claude = value
        .strip_prefix("claude-")
        .map(|rest| match rest.rsplit_once('-') {
            Some((head, date)) if date.len() == 8 && date.chars().all(|c| c.is_ascii_digit()) => {
                head
            }
            _ => rest,
        });
    let Some(id) = claude.filter(|id| !id.is_empty()) else {
        return if !value.is_empty() && value.chars().all(|c| c.is_ascii_alphabetic()) {
            option_text(locale, &readable(value, value))
        } else {
            value.to_owned()
        };
    };
    let mut parts: Vec<String> = Vec::new();
    for part in id.split('-') {
        let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.');
        match parts.last_mut() {
            Some(last) if digits(part) && digits(last) => {
                last.push('.');
                last.push_str(part);
            }
            _ => parts.push(part.to_owned()),
        }
    }
    parts
        .iter()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Which options the toolbar shows and which go to "More options", in the fixed order.
pub fn partition(options: &[ConfigOption]) -> (Vec<&ConfigOption>, Vec<&ConfigOption>) {
    let offered: Vec<&ConfigOption> = options.iter().filter(|o| !o.choices.is_empty()).collect();
    let mut shown: Vec<&ConfigOption> = Vec::new();
    fn pick<'a>(shown: &mut Vec<&'a ConfigOption>, found: Option<&'a ConfigOption>) {
        if let Some(found) = found {
            if !shown.iter().any(|s| s.id == found.id) {
                shown.push(found);
            }
        }
    }
    let governs = |o: &ConfigOption| {
        let id = o.id.to_lowercase();
        id.contains("permission") || id.contains("sandbox")
    };
    pick(
        &mut shown,
        offered
            .iter()
            .copied()
            .find(|o| o.category == ConfigCategory::Model),
    );
    pick(
        &mut shown,
        offered
            .iter()
            .copied()
            .find(|o| o.category == ConfigCategory::ThoughtLevel),
    );
    let mode = offered
        .iter()
        .copied()
        .find(|o| o.category == ConfigCategory::Mode && governs(o))
        .or_else(|| {
            offered
                .iter()
                .copied()
                .find(|o| o.category == ConfigCategory::Mode)
        });
    pick(&mut shown, mode);
    pick(
        &mut shown,
        offered.iter().copied().find(|o| {
            format!("{} {}", o.id, o.name)
                .to_lowercase()
                .contains("approval")
        }),
    );
    for &option in &offered {
        let danger = option
            .choices
            .iter()
            .any(|c| c.value == option.current_value && is_danger(option, c));
        if danger {
            pick(&mut shown, Some(option));
        }
    }
    let mut rest: Vec<&ConfigOption> = offered
        .iter()
        .filter(|o| !shown.iter().any(|s| s.id == o.id))
        .copied()
        .collect();
    rest.sort_by_key(|o| o.category != ConfigCategory::Mode);
    (shown, rest)
}

// --- settings row --------------------------------------------------------------------------------

/// More choices than this get a searchable list.
pub const SEARCHABLE_AFTER: usize = 12;

/// Every space-separated term has to appear in the label, name, value or group.
pub fn choice_matches(choice: &Choice, name: &str, query: &str) -> bool {
    let haystack = format!(
        "{} {name} {} {}",
        choice.label, choice.value, choice.section
    )
    .to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|term| haystack.contains(term))
}

/// What "Reset to default" picks on a dangerous value: the default, else the first safe choice.
pub fn reset_value<'a>(
    choices: &'a [Choice],
    current: &str,
    default: Option<&'a str>,
) -> Option<&'a str> {
    choices.iter().find(|c| c.value == current && c.danger)?;
    let safe = default.or_else(|| choices.iter().find(|c| !c.danger).map(|c| c.value.as_str()))?;
    (safe != current && choices.iter().any(|c| c.value == safe)).then_some(safe)
}

/// A primary setting as the fit sees it.
#[derive(Debug, Clone, Copy)]
pub struct FitSlot {
    /// Natural width.
    pub width: f32,
    pub model: bool,
    /// An active danger mode never moves into the overflow menu.
    pub danger: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct FitRow {
    /// Narrowest width a labelled model picker reaches by truncating its label.
    pub model_min: f32,
    pub icon: f32,
    pub more: f32,
    pub gap: f32,
    pub available: f32,
    /// The overflow menu holds other settings, so its button shows anyway.
    pub has_extra: bool,
}

/// How the settings shrink, by slot index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fit {
    pub hidden: BTreeSet<usize>,
    pub icon_only: BTreeSet<usize>,
    pub wrap: bool,
}

/// Keeps the composer controls on one line (`composerFit.ts`): settings other than the model
/// become icons from the last backwards, then the safe ones move into the overflow menu. The
/// model label truncates after that and becomes an icon last; then the row wraps.
pub fn fit_slots(slots: &[FitSlot], row: FitRow) -> Fit {
    let mut fit = Fit::default();
    let width = |fit: &Fit, truncated: bool| {
        let mut total = 0.0;
        let mut shown = 0;
        for (index, slot) in slots.iter().enumerate() {
            if fit.hidden.contains(&index) {
                continue;
            }
            shown += 1;
            total += if fit.icon_only.contains(&index) {
                row.icon
            } else if truncated && slot.model {
                slot.width.min(row.model_min)
            } else {
                slot.width
            };
        }
        if row.has_extra || !fit.hidden.is_empty() {
            total += row.more;
            shown += 1;
        }
        total + row.gap * (shown as f32 - 1.0).max(0.0)
    };
    let fits = |fit: &Fit, truncated: bool| width(fit, truncated) <= row.available + 0.5;
    let backwards = || (0..slots.len()).rev();
    for index in backwards().filter(|&i| !slots[i].model) {
        if fits(&fit, false) {
            break;
        }
        fit.icon_only.insert(index);
    }
    for index in backwards().filter(|&i| !slots[i].model && !slots[i].danger) {
        if fits(&fit, false) {
            break;
        }
        fit.hidden.insert(index);
        fit.icon_only.remove(&index);
    }
    for index in backwards().filter(|&i| slots[i].model) {
        if fits(&fit, true) {
            break;
        }
        fit.icon_only.insert(index);
    }
    fit.wrap = !fits(&fit, true);
    fit
}

// --- mention targets -----------------------------------------------------------------------------

/// The agent's skills, plugins and apps matching a query: a name starting with it (or containing
/// `:query`) first, then by match position. Thirty at most, six before anything is typed; the
/// result is ordered skills, plugins, apps.
pub fn rank_targets<'a>(targets: &'a [MentionTarget], query: &str) -> Vec<&'a MentionTarget> {
    let query = query.to_lowercase();
    let limit = if query.is_empty() { 6 } else { 30 };
    let mut hits: Vec<(usize, &MentionTarget)> = targets
        .iter()
        .filter_map(|target| {
            let name = target.name.to_lowercase();
            let at = name.find(&query)?;
            let first = at == 0 || name.contains(&format!(":{query}"));
            Some((if first { 0 } else { 1 + at }, target))
        })
        .collect();
    hits.sort_by_key(|(rank, target)| (*rank, target.name.to_lowercase()));
    hits.truncate(limit);
    hits.sort_by_key(|(_, target)| match target.kind {
        MentionKind::Skill => 0,
        MentionKind::Plugin => 1,
        MentionKind::App => 2,
    });
    hits.into_iter().map(|(_, target)| target).collect()
}

// --- commands ------------------------------------------------------------------------------------

fn leading_command(draft: &str) -> Option<&str> {
    let rest = draft.strip_prefix('/')?;
    let mut chars = rest.char_indices();
    let (_, first) = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    let end = chars
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '.' | '-')))
        .map_or(rest.len(), |(at, _)| at);
    let name = &rest[..end];
    rest[end..]
        .chars()
        .next()
        .is_none_or(char::is_whitespace)
        .then_some(name)
}

/// The command a message starts with when it would take the agent to another conversation.
pub fn leaving_command<'a>(draft: &str, commands: &'a [SlashCommand]) -> Option<&'a str> {
    let name = draft.strip_prefix('/')?.split(char::is_whitespace).next()?;
    commands
        .iter()
        .find(|c| c.leaves_thread == Some(true) && c.name == name)
        .map(|c| c.name.as_str())
}

/// The command a message starts with when the agent did not report that command, so the user
/// sees the text goes to the agent exactly as typed.
pub fn unlisted_command<'a>(
    draft: &'a str,
    commands: &[SlashCommand],
    images: usize,
) -> Option<&'a str> {
    let name = leading_command(draft.trim_start())?;
    let Some(command) = commands.iter().find(|c| c.name.eq_ignore_ascii_case(name)) else {
        return Some(name);
    };
    if command.leaves_thread == Some(true) {
        return leaving_command(draft, commands).is_none().then_some(name);
    }
    let native = command.native == Some(true)
        && (images > 0
            || name != command.name
            || (command.input_hint.is_none() && draft.trim() != format!("/{name}")));
    native.then_some(name)
}

/// The `/` token the command menu completes: everything from the start to the caret.
pub fn command_query(before_caret: &str) -> Option<&str> {
    before_caret
        .strip_prefix('/')
        .filter(|query| !query.chars().any(char::is_whitespace))
}

/// Whether an `@` after this character starts a mention rather than continuing an address or a
/// path. Scripts written without spaces between words need none before it.
fn starts_mention(previous: char) -> bool {
    let unspaced = matches!(previous,
        '\u{0E00}'..='\u{0EFF}' | '\u{1000}'..='\u{109F}' | '\u{1100}'..='\u{11FF}'
        | '\u{1780}'..='\u{17FF}' | '\u{2E80}'..='\u{A4CF}' | '\u{AC00}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FAFF}' | '\u{FF66}'..='\u{FFDC}' | '\u{20000}'..='\u{3FFFF}');
    previous.is_whitespace()
        || "([{\"'".contains(previous)
        || unspaced
        || !previous.is_ascii() && !previous.is_alphanumeric()
}

/// The `@` token the mention menu completes: its byte offset and query.
pub fn mention_query(before_caret: &str) -> Option<(usize, &str)> {
    let at = before_caret.rfind('@')?;
    let query = &before_caret[at + 1..];
    let starts = before_caret[..at].chars().next_back();
    (starts.is_none_or(starts_mention) && !query.chars().any(char::is_whitespace))
        .then_some((at, query))
}

/// Commands whose name contains the query, in the agent's order.
pub fn matching_commands<'a>(commands: &'a [SlashCommand], query: &str) -> Vec<&'a SlashCommand> {
    let query = query.to_lowercase();
    commands
        .iter()
        .filter(|c| c.leaves_thread != Some(true) && c.name.to_lowercase().contains(&query))
        .collect()
}

/// Whether this Enter sends the draft; otherwise it adds a line.
pub fn enter_sends(
    pref: SendKey,
    platform_modifier: bool,
    other_modifier: bool,
    shift: bool,
    draft: &str,
) -> bool {
    if shift || other_modifier {
        return false;
    }
    if platform_modifier {
        return true;
    }
    match pref {
        SendKey::Enter => true,
        SendKey::ModEnterMultiline => !draft.contains('\n'),
        SendKey::ModEnter => false,
    }
}

/// The one stretch of `from` to replace, and with what, to turn it into `to`.
pub fn changed_range<'a>(from: &str, to: &'a str) -> (std::ops::Range<usize>, &'a str) {
    let same = |a: char, b: char| (a == b).then_some(a.len_utf8());
    let start: usize = from
        .chars()
        .zip(to.chars())
        .map_while(|(a, b)| same(a, b))
        .sum();
    let kept: usize = from[start..]
        .chars()
        .rev()
        .zip(to[start..].chars().rev())
        .map_while(|(a, b)| same(a, b))
        .sum();
    (start..from.len() - kept, &to[start..to.len() - kept])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(name: &str, hint: Option<&str>, native: bool, leaves: bool) -> SlashCommand {
        SlashCommand {
            native: native.then_some(true),
            leaves_thread: leaves.then_some(true),
            name: name.into(),
            description: None,
            input_hint: hint.map(Into::into),
        }
    }

    #[test]
    fn warns_about_commands_that_would_go_out_as_text() {
        let commands = [
            command("compact", None, true, false),
            command("review", Some("args"), false, false),
            command("new", None, false, true),
        ];
        assert_eq!(unlisted_command("/nope x", &commands, 0), Some("nope"));
        assert_eq!(unlisted_command("/usr/bin", &commands, 0), None);
        assert_eq!(unlisted_command("/2024", &commands, 0), None);
        assert_eq!(unlisted_command("/review a", &commands, 0), None);
        assert_eq!(unlisted_command("/Compact", &commands, 0), Some("Compact"));
        assert_eq!(unlisted_command("/compact", &commands, 1), Some("compact"));
        assert_eq!(unlisted_command("/compact", &commands, 0), None);
        assert_eq!(leaving_command("/new now", &commands), Some("new"));
        assert_eq!(leaving_command("/New", &commands), None);
    }

    #[test]
    fn finds_menu_triggers() {
        assert_eq!(command_query("/re"), Some("re"));
        assert_eq!(command_query("a /re"), None);
        assert_eq!(mention_query("see @src/ma"), Some((4, "src/ma")));
        assert_eq!(mention_query("看看@src"), Some((6, "src")));
        assert_eq!(mention_query("파일을@"), Some((9, "")));
        assert_eq!(mention_query("（@a"), Some((3, "a")));
        for none in ["a@b", "é@b", "1@b", "foo/@types", "a_@b", "a.@b"] {
            assert_eq!(mention_query(none), None, "{none}");
        }
    }

    #[test]
    fn enter_follows_the_send_key_preference() {
        use SendKey::*;
        assert!(enter_sends(Enter, false, false, false, "a"));
        assert!(!enter_sends(Enter, false, false, true, "a"));
        assert!(!enter_sends(ModEnterMultiline, false, false, false, "a\nb"));
        assert!(enter_sends(ModEnterMultiline, false, false, false, "a"));
        assert!(!enter_sends(ModEnter, false, false, false, "a"));
        assert!(enter_sends(ModEnter, true, false, false, "a"));
    }

    #[test]
    fn labels_and_flags_choices_like_the_web() {
        assert_eq!(readable("acceptEdits", "acceptEdits"), "Accept edits");
        assert_eq!(
            recorded_label(None, "claude-sonnet-4-5-20250929", "en"),
            "Sonnet 4.5"
        );
        let option = ConfigOption {
            id: "approval_policy".into(),
            name: "Approval".into(),
            description: None,
            category: ConfigCategory::Other,
            current_value: "never".into(),
            choices: vec![ConfigChoice {
                value: "never".into(),
                name: "Never".into(),
                description: None,
                group: None,
                danger: false,
            }],
        };
        assert!(is_danger(&option, &option.choices[0]));
        let (shown, rest) = partition(std::slice::from_ref(&option));
        assert_eq!((shown.len(), rest.len()), (1, 0));
    }
}

#[cfg(test)]
mod fit_tests {
    use super::*;

    fn slots(danger: [bool; 3]) -> [FitSlot; 3] {
        let slot = |width, model, danger| FitSlot {
            width,
            model,
            danger,
        };
        [
            slot(200.0, true, danger[0]),
            slot(90.0, false, danger[1]),
            slot(100.0, false, danger[2]),
        ]
    }

    fn row(available: f32) -> FitRow {
        FitRow {
            model_min: 88.0,
            icon: 30.0,
            more: 30.0,
            gap: 2.0,
            available,
            has_extra: false,
        }
    }

    fn set(indexes: &[usize]) -> BTreeSet<usize> {
        indexes.iter().copied().collect()
    }

    #[test]
    fn settings_become_icons_then_move_then_the_model_shrinks() {
        let safe = slots([false; 3]);
        assert_eq!(fit_slots(&safe, row(400.0)), Fit::default());
        assert_eq!(fit_slots(&safe, row(330.0)).icon_only, set(&[2]));
        assert_eq!(fit_slots(&safe, row(270.0)).icon_only, set(&[1, 2]));
        let moved = fit_slots(&safe, row(263.0));
        // Moving one icon into the overflow button saves nothing, so the next one follows.
        assert_eq!((moved.hidden, moved.icon_only), (set(&[1, 2]), set(&[])));
        let narrow = fit_slots(&safe, row(130.0));
        assert_eq!((narrow.hidden, narrow.wrap), (set(&[1, 2]), false));
        assert!(narrow.icon_only.is_empty());
        let tiny = fit_slots(&safe, row(65.0));
        assert_eq!((tiny.icon_only, tiny.wrap), (set(&[0]), false));
        assert!(fit_slots(&safe, row(40.0)).wrap);
    }

    #[test]
    fn an_active_danger_setting_is_never_hidden() {
        let fit = fit_slots(&slots([false, false, true]), row(150.0));
        assert_eq!(fit.hidden, set(&[1]));
        assert!(fit.icon_only.contains(&2));
    }

    #[test]
    fn mention_targets_rank_by_name_and_group_by_kind() {
        let target = |kind, name: &str| MentionTarget {
            kind,
            name: name.into(),
            description: None,
            insert: format!("${name}"),
        };
        let list = [
            target(MentionKind::App, "pdf"),
            target(MentionKind::Skill, "xpdf"),
            target(MentionKind::Skill, "docs:pdf"),
            target(MentionKind::Plugin, "sheets"),
        ];
        let names = |query| -> Vec<&str> {
            rank_targets(&list, query)
                .iter()
                .map(|t| t.name.as_str())
                .collect()
        };
        assert_eq!(names("PDF"), ["docs:pdf", "xpdf", "pdf"]);
        assert_eq!(names("").len(), 4);
        let many: Vec<MentionTarget> = (0..40)
            .map(|i| target(MentionKind::Skill, &format!("s{i:02}")))
            .collect();
        assert_eq!(rank_targets(&many, "").len(), 6);
        assert_eq!(rank_targets(&many, "s").len(), 30);
    }

    #[test]
    fn search_terms_and_the_reset_choice() {
        let choice = |value: &str, danger| Choice {
            value: value.into(),
            label: format!("Model {value}"),
            description: None,
            section: "Anthropic".into(),
            danger,
        };
        assert!(choice_matches(
            &choice("opus", false),
            "claude-opus",
            "anth OPUS"
        ));
        assert!(!choice_matches(
            &choice("opus", false),
            "claude-opus",
            "anth haiku"
        ));
        let list = [choice("ask", false), choice("yolo", true)];
        assert_eq!(reset_value(&list, "yolo", None), Some("ask"));
        assert_eq!(reset_value(&list, "yolo", Some("yolo")), None);
        assert_eq!(reset_value(&list, "ask", None), None);
    }

    #[test]
    fn an_edit_is_the_one_stretch_that_differs() {
        for (from, to, range, text) in [
            ("see @alp here", "see @alpha.py here", 8..8, "ha.py"),
            ("aa", "aaa", 2..2, "a"),
            ("a你b", "a好b", 1..4, "好"),
            ("gone", "", 0..4, ""),
        ] {
            assert_eq!(changed_range(from, to), (range, text), "{from} -> {to}");
        }
    }
}

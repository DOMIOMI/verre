//! Remappable shortcuts, as `apps/web/src/lib/keyboard.ts` defines them. A shortcut is written
//! `mod+shift+k`; `mod` is ⌘ on macOS and Ctrl elsewhere, and keys name the physical key.

use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Command {
    Palette,
    NewThread,
    Sidebar,
    PreviousThread,
    NextThread,
    NextWaiting,
    NavBack,
    NavForward,
    Find,
    QuoteSelection,
    PreviousTurn,
    NextTurn,
    Changes,
    RawLog,
    FocusComposer,
    Stop,
    VoiceHold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    App,
    Thread,
    Composer,
}

/// Every command, in the order settings list them.
pub const COMMANDS: [Command; 17] = [
    Command::Palette,
    Command::NewThread,
    Command::Sidebar,
    Command::PreviousThread,
    Command::NextThread,
    Command::NextWaiting,
    Command::NavBack,
    Command::NavForward,
    Command::Find,
    Command::QuoteSelection,
    Command::PreviousTurn,
    Command::NextTurn,
    Command::Changes,
    Command::RawLog,
    Command::FocusComposer,
    Command::Stop,
    Command::VoiceHold,
];

impl Command {
    /// The name preferences store a binding under.
    pub fn id(self) -> &'static str {
        match self {
            Command::Palette => "palette",
            Command::NewThread => "newThread",
            Command::Sidebar => "sidebar",
            Command::PreviousThread => "previousThread",
            Command::NextThread => "nextThread",
            Command::NextWaiting => "nextWaiting",
            Command::NavBack => "navBack",
            Command::NavForward => "navForward",
            Command::Find => "find",
            Command::QuoteSelection => "quoteSelection",
            Command::PreviousTurn => "previousTurn",
            Command::NextTurn => "nextTurn",
            Command::Changes => "changes",
            Command::RawLog => "rawLog",
            Command::FocusComposer => "focusComposer",
            Command::Stop => "stop",
            Command::VoiceHold => "voiceHold",
        }
    }

    /// The message key naming the command.
    pub fn label(self) -> &'static str {
        match self {
            Command::Palette => "keys.palette",
            Command::NewThread => "keys.newThread",
            Command::Sidebar => "keys.sidebar",
            Command::PreviousThread => "keys.previousThread",
            Command::NextThread => "keys.nextThread",
            Command::NextWaiting => "keys.nextWaiting",
            Command::NavBack => "keys.navBack",
            Command::NavForward => "keys.navForward",
            Command::Find => "keys.find",
            Command::QuoteSelection => "keys.quoteSelection",
            Command::PreviousTurn => "keys.previousTurn",
            Command::NextTurn => "keys.nextTurn",
            Command::Changes => "keys.changes",
            Command::RawLog => "keys.rawLog",
            Command::FocusComposer => "keys.focusComposer",
            Command::Stop => "keys.stop",
            Command::VoiceHold => "keys.voiceHold",
        }
    }

    pub fn group(self) -> Group {
        match self {
            Command::Find
            | Command::QuoteSelection
            | Command::PreviousTurn
            | Command::NextTurn
            | Command::Changes
            | Command::RawLog => Group::Thread,
            Command::FocusComposer | Command::Stop | Command::VoiceHold => Group::Composer,
            _ => Group::App,
        }
    }

    pub fn default_binding(self) -> &'static str {
        match self {
            Command::Palette => "mod+k",
            Command::NewThread => "mod+n",
            Command::Sidebar => "mod+b",
            Command::Find => "mod+f",
            Command::QuoteSelection => "mod+shift+q",
            Command::PreviousTurn => "alt+shift+arrowup",
            Command::NextTurn => "alt+shift+arrowdown",
            Command::PreviousThread => "alt+arrowup",
            Command::NextThread => "alt+arrowdown",
            Command::NextWaiting => "mod+j",
            Command::NavBack => "alt+arrowleft",
            Command::NavForward => "alt+arrowright",
            Command::Changes => "mod+shift+d",
            Command::RawLog => "mod+shift+l",
            Command::FocusComposer => "mod+l",
            Command::Stop => "escape",
            Command::VoiceHold => "mod+shift+m",
        }
    }
}

/// The binding in effect; an empty string means the shortcut is turned off. A saved choice of a
/// key that is now reserved, such as Ctrl+C from an older version, falls back to the default.
pub fn binding(overrides: &BTreeMap<String, String>, command: Command) -> &str {
    overrides
        .get(command.id())
        .filter(|chosen| Press::parse(chosen).is_none_or(|press| reserved(&press).is_none()))
        .map_or_else(|| command.default_binding(), String::as_str)
}

/// A key press: the modifiers held and the physical key's token.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Press {
    /// ⌘ on macOS, Ctrl elsewhere.
    pub primary: bool,
    /// Ctrl on macOS.
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

impl Press {
    pub fn parse(shortcut: &str) -> Option<Self> {
        if shortcut.is_empty() {
            return None;
        }
        let shortcut = shortcut.to_lowercase();
        let mut parts: Vec<&str> = shortcut.split('+').collect();
        let key = parts.pop().filter(|key| !key.is_empty())?;
        Some(Self {
            primary: parts.contains(&"mod"),
            ctrl: parts.contains(&"ctrl"),
            alt: parts.contains(&"alt"),
            shift: parts.contains(&"shift"),
            key: key.to_owned(),
        })
    }

    pub fn shortcut(&self) -> String {
        let mut parts = Vec::new();
        if self.primary {
            parts.push("mod");
        }
        if self.ctrl {
            parts.push("ctrl");
        }
        if self.alt {
            parts.push("alt");
        }
        if self.shift {
            parts.push("shift");
        }
        parts.push(&self.key);
        parts.join("+")
    }

    pub fn matches(&self, shortcut: &str) -> bool {
        Self::parse(shortcut).is_some_and(|parsed| parsed == *self)
    }

    /// Without Ctrl, ⌘ or Alt the key would type into a text field.
    pub fn is_bare(&self) -> bool {
        !self.primary && !self.ctrl && !self.alt
    }
}

/// `Ctrl+Shift+K`, or `⇧⌘K` on macOS; empty for a shortcut that is off.
pub fn format(shortcut: &str, mac: bool) -> String {
    let Some(press) = Press::parse(shortcut) else {
        return String::new();
    };
    let key = match press.key.as_str() {
        "arrowup" => "↑".into(),
        "arrowdown" => "↓".into(),
        "arrowleft" => "←".into(),
        "arrowright" => "→".into(),
        "escape" => "Esc".into(),
        "enter" => if mac { "↩" } else { "Enter" }.into(),
        "space" => "Space".into(),
        "tab" => "Tab".into(),
        "backspace" => if mac { "⌫" } else { "Backspace" }.into(),
        "delete" => "Del".into(),
        "pageup" => "PgUp".into(),
        "pagedown" => "PgDn".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        other => other.to_uppercase(),
    };
    let held: [(bool, &str, &str); 4] = if mac {
        [
            (press.ctrl, "⌃", ""),
            (press.alt, "⌥", ""),
            (press.shift, "⇧", ""),
            (press.primary, "⌘", ""),
        ]
    } else {
        [
            (press.primary, "Ctrl", "+"),
            (press.alt, "Alt", "+"),
            (press.shift, "Shift", "+"),
            (false, "", ""),
        ]
    };
    let mut out: String = held
        .iter()
        .filter(|(on, _, _)| *on)
        .flat_map(|(_, name, joiner)| [*name, *joiner])
        .collect();
    out.push_str(&key);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    NeedsModifier,
    /// Already used; the message key naming what uses it.
    Taken(&'static str),
}

/// Keys the app handles itself before any remappable command sees them.
fn reserved(press: &Press) -> Option<&'static str> {
    if press.key == "enter" {
        return Some("keys.messageBox");
    }
    let mod_only = press.primary && !press.ctrl && !press.alt;
    // Copy, cut, paste, select all, undo and redo belong to the text fields.
    let editing: &[&str] = if press.shift {
        &["v", "z"]
    } else {
        &["a", "c", "v", "x", "y", "z"]
    };
    if mod_only && editing.contains(&press.key.as_str()) {
        return Some("keys.editing");
    }
    if mod_only && (press.key == "=" || press.key == "-" || (press.key == "0" && !press.shift)) {
        return Some("keys.zoom");
    }
    let alt_only = press.alt && !press.primary && !press.ctrl && !press.shift;
    if alt_only && matches!(press.key.as_bytes(), [b'1'..=b'9']) {
        return Some("keys.jumpActive");
    }
    if press.key == "f6" && press.is_bare() && !press.shift {
        return Some("native.otherPane");
    }
    None
}

/// Why `command` cannot use `shortcut`; recording and resetting both go through this.
pub fn problem(
    overrides: &BTreeMap<String, String>,
    command: Command,
    shortcut: &str,
) -> Option<Problem> {
    if shortcut.is_empty() {
        return None;
    }
    let Some(press) = Press::parse(shortcut) else {
        return Some(Problem::NeedsModifier);
    };
    let function_key = press
        .key
        .strip_prefix('f')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let stands_alone = function_key || (command == Command::Stop && press.key == "escape");
    if press.is_bare() && !stands_alone {
        return Some(Problem::NeedsModifier);
    }
    if let Some(label) = reserved(&press) {
        return Some(Problem::Taken(label));
    }
    COMMANDS
        .into_iter()
        .find(|other| *other != command && binding(overrides, *other) == shortcut)
        .map(|other| Problem::Taken(other.label()))
}

/// The key behind a symbol a US layout types with Shift, for platforms that report the typed
/// character and drop the Shift.
/// The digit of a number-row key on a layout that types punctuation there, which GPUI reports
/// instead of the key's position. `layout` is the system's name for the layout.
pub fn number_row(key: &str, layout: &str) -> Option<&'static str> {
    const DIGITS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
    const FRENCH: [&str; 10] = ["&", "é", "\"", "'", "(", "-", "è", "_", "ç", "à"];
    const BELGIAN: [&str; 10] = ["&", "é", "\"", "'", "(", "§", "è", "!", "ç", "à"];
    let layout = layout.to_lowercase();
    let row = if layout.contains("belgian") {
        BELGIAN
    } else if (layout.contains("french") || layout.contains("azerty"))
        && ![
            "canad",
            "swiss",
            "switzerland",
            "bepo",
            "bépo",
            "dvorak",
            "qwerty",
        ]
        .iter()
        .any(|other| layout.contains(other))
    {
        FRENCH
    } else {
        return None;
    };
    // Linux names the letters instead of typing them.
    let key = match key {
        "eacute" => "é",
        "egrave" => "è",
        "ccedilla" => "ç",
        "agrave" => "à",
        "section" => "§",
        key => key,
    };
    row.iter()
        .position(|typed| *typed == key)
        .map(|at| DIGITS[at])
}

pub fn unshifted(symbol: &str) -> Option<&'static str> {
    const SYMBOLS: &str = "!@#$%^&*()_+{}|:\"<>?~";
    const KEYS: [&str; 21] = [
        "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "=", "[", "]", "\\", ";", "'", ",",
        ".", "/", "`",
    ];
    let mut chars = symbol.chars();
    let (first, None) = (chars.next()?, chars.next()) else {
        return None;
    };
    SYMBOLS.find(first).map(|at| KEYS[at])
}

/// Whether a shortcut can name this key.
pub fn is_token(key: &str) -> bool {
    const NAMED: [&str; 14] = [
        "space",
        "enter",
        "escape",
        "tab",
        "backspace",
        "delete",
        "arrowup",
        "arrowdown",
        "arrowleft",
        "arrowright",
        "home",
        "end",
        "pageup",
        "pagedown",
    ];
    if let [byte] = key.as_bytes() {
        return byte.is_ascii_lowercase()
            || byte.is_ascii_digit()
            || b"=-[]\\;',./`".contains(byte);
    }
    NAMED.contains(&key)
        || key
            .strip_prefix('f')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=19).contains(&n))
}

/// What a key press does to the shortcut being recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recorded {
    /// Keep what was there.
    Cancel,
    TurnOff,
    /// The new shortcut, still to be checked with [`problem`].
    Bind(String),
    /// Not a key a shortcut can use.
    Wait,
}

/// `mac` says whether `ctrl` is a key of its own; elsewhere it is the Windows key, which takes
/// no part in shortcuts.
pub fn record(command: Command, press: &Press, mac: bool) -> Recorded {
    let plain = !press.primary && !press.ctrl && !press.alt && !press.shift;
    if plain && press.key == "escape" && command != Command::Stop {
        return Recorded::Cancel;
    }
    if plain && (press.key == "backspace" || press.key == "delete") {
        return Recorded::TurnOff;
    }
    if !is_token(&press.key) {
        return Recorded::Wait;
    }
    let mut press = press.clone();
    press.ctrl &= mac;
    Recorded::Bind(press.shortcut())
}

/// The overrides after `command` takes `shortcut`: its default is not stored, and an empty
/// string turns it off.
pub fn rebind(
    overrides: &BTreeMap<String, String>,
    command: Command,
    shortcut: &str,
) -> BTreeMap<String, String> {
    let mut next = overrides.clone();
    if shortcut == command.default_binding() {
        next.remove(command.id());
    } else {
        next.insert(command.id().to_owned(), shortcut.to_owned());
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_row_counts_where_it_types_punctuation() {
        for (key, digit) in [("&", "1"), ("eacute", "2"), ("è", "7"), ("à", "0")] {
            assert_eq!(number_row(key, "French"), Some(digit), "{key}");
        }
        assert_eq!(number_row("§", "Belgian (Period)"), Some("6"));
        assert_eq!(number_row("&", "English (US)"), None);
        assert_eq!(number_row("(", "Canadian French"), None);
        assert_eq!(number_row("a", "French"), None);
    }

    fn press(shortcut: &str) -> Press {
        Press::parse(shortcut).unwrap()
    }

    #[test]
    fn shortcuts_parse_and_print() {
        assert_eq!(press("Mod+Shift+K").shortcut(), "mod+shift+k");
        assert!(press("mod+k").matches("mod+k"));
        assert!(!press("mod+shift+k").matches("mod+k"));
        assert_eq!(format("mod+shift+d", false), "Ctrl+Shift+D");
        assert_eq!(format("mod+shift+d", true), "⇧⌘D");
        assert_eq!(format("alt+arrowup", false), "Alt+↑");
        assert_eq!(format("escape", false), "Esc");
        assert_eq!(format("", false), "");
    }

    #[test]
    fn bindings_refuse_typing_reserved_and_taken_keys() {
        let none = BTreeMap::new();
        assert_eq!(binding(&none, Command::NewThread), "mod+n");
        assert_eq!(
            problem(&none, Command::Palette, "k"),
            Some(Problem::NeedsModifier)
        );
        assert_eq!(problem(&none, Command::Stop, "escape"), None);
        assert_eq!(problem(&none, Command::Find, "f3"), None);
        assert_eq!(
            problem(&none, Command::Palette, "mod+b"),
            Some(Problem::Taken("keys.sidebar"))
        );
        assert_eq!(
            problem(&none, Command::Find, "mod+="),
            Some(Problem::Taken("keys.zoom"))
        );
        assert_eq!(
            problem(&none, Command::Find, "alt+3"),
            Some(Problem::Taken("keys.jumpActive"))
        );
        assert_eq!(
            problem(&none, Command::Find, "mod+enter"),
            Some(Problem::Taken("keys.messageBox"))
        );
        let off = BTreeMap::from([("sidebar".to_owned(), String::new())]);
        assert_eq!(binding(&off, Command::Sidebar), "");
        assert_eq!(problem(&off, Command::Palette, "mod+b"), None);
    }

    #[test]
    fn recording_reads_escape_backspace_and_physical_keys() {
        assert_eq!(unshifted("!"), Some("1"));
        assert_eq!(unshifted("?"), Some("/"));
        assert_eq!(unshifted("~"), Some("`"));
        assert_eq!(unshifted("a"), None);
        assert_eq!(unshifted("enter"), None);
        for key in ["a", "7", "\\", "`", "f19", "pageup"] {
            assert!(is_token(key), "{key}");
        }
        for key in ["é", "A", "f20", "insert", "+", ""] {
            assert!(!is_token(key), "{key}");
        }
        let record = |command, shortcut| record(command, &press(shortcut), false);
        assert_eq!(record(Command::Find, "escape"), Recorded::Cancel);
        assert_eq!(
            record(Command::Stop, "escape"),
            Recorded::Bind("escape".into())
        );
        assert_eq!(record(Command::Find, "backspace"), Recorded::TurnOff);
        assert_eq!(record(Command::Find, "delete"), Recorded::TurnOff);
        assert_eq!(
            record(Command::Find, "mod+backspace"),
            Recorded::Bind("mod+backspace".into())
        );
        assert_eq!(record(Command::Find, "mod+insert"), Recorded::Wait);
        // The Windows key is not part of the shortcut it leaves behind.
        assert_eq!(record(Command::Find, "ctrl+k"), Recorded::Bind("k".into()));
    }

    #[test]
    fn a_default_is_not_stored() {
        let none = BTreeMap::new();
        let changed = rebind(&none, Command::Find, "mod+g");
        assert_eq!(changed["find"], "mod+g");
        assert_eq!(rebind(&changed, Command::Find, "mod+f"), none);
        assert_eq!(rebind(&none, Command::Find, "")["find"], "");
    }

    #[test]
    fn keeps_the_text_editing_keys_for_the_text_fields() {
        let none = BTreeMap::new();
        for key in [
            "mod+c",
            "mod+v",
            "mod+x",
            "mod+a",
            "mod+z",
            "mod+y",
            "mod+shift+z",
            "mod+shift+v",
        ] {
            assert_eq!(
                problem(&none, Command::Stop, key),
                Some(Problem::Taken("keys.editing")),
                "{key}"
            );
        }
        let saved = |value: &str| BTreeMap::from([(Command::Stop.id().to_owned(), value.into())]);
        assert_eq!(
            binding(&saved("mod+c"), Command::Stop),
            Command::Stop.default_binding()
        );
        assert_eq!(binding(&saved(""), Command::Stop), "");
        for command in COMMANDS {
            assert_eq!(problem(&none, command, command.default_binding()), None);
        }
    }

    #[test]
    fn lets_a_function_key_stand_alone() {
        let none = BTreeMap::new();
        for key in ["f1", "f9", "f12", "f19"] {
            assert_eq!(problem(&none, Command::Palette, key), None, "{key}");
        }
        assert_eq!(
            problem(&none, Command::Palette, "a"),
            Some(Problem::NeedsModifier)
        );
    }
}

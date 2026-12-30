//! Key presses in the terms the saved shortcuts use.

use std::rc::Rc;

use gpui_kit::{App, Global, Keystroke, Modifiers, Window};
use verre_client::keyboard::{self, Command, Press};

use crate::model::Model;

pub type Recorder = Rc<dyn Fn(&Press, &mut Window, &mut App)>;

/// A setting recording a shortcut takes every key press until it is done.
#[derive(Default)]
pub struct Capture(pub Option<Recorder>);

impl Global for Capture {}

/// The digit of a number-row key that types punctuation, as on French keyboards.
pub fn number_row(keystroke: &Keystroke, cx: &App) -> Option<&'static str> {
    keyboard::number_row(&keystroke.key, cx.keyboard_layout().name())
}

pub fn press(keystroke: &Keystroke, cx: &App) -> Press {
    let modifiers = keystroke.modifiers;
    let mac = cfg!(target_os = "macos");
    let primary = if mac {
        modifiers.platform
    } else {
        modifiers.control
    };
    let mut shift = modifiers.shift;
    let digit = number_row(keystroke, cx);
    let key = match digit.unwrap_or(&keystroke.key) {
        "up" => "arrowup",
        "down" => "arrowdown",
        "left" => "arrowleft",
        "right" => "arrowright",
        // Saved shortcuts name the key: Shift+1 arrives here as "!" with Shift already spent.
        other => match keyboard::unshifted(other) {
            Some(physical) => {
                shift = true;
                physical
            }
            None => other,
        },
    };
    // AltGr reports Ctrl+Alt on Windows but types a character, so it spells no shortcut.
    let typed = !mac
        && primary
        && modifiers.alt
        && keystroke
            .key_char
            .as_ref()
            .is_some_and(|typed| !typed.eq_ignore_ascii_case(&keystroke.key));
    Press {
        primary,
        // Elsewhere the Windows key never takes part in a shortcut.
        ctrl: if mac {
            modifiers.control
        } else {
            modifiers.platform
        },
        alt: modifiers.alt,
        shift,
        key: if typed { String::new() } else { key.to_owned() },
    }
}
/// The modifiers held, in a shortcut's terms.
pub fn held(modifiers: &Modifiers) -> Press {
    let mac = cfg!(target_os = "macos");
    Press {
        primary: if mac {
            modifiers.platform
        } else {
            modifiers.control
        },
        ctrl: if mac {
            modifiers.control
        } else {
            modifiers.platform
        },
        alt: modifiers.alt,
        shift: modifiers.shift,
        key: String::new(),
    }
}

/// The shortcut a command runs on, formatted for this platform; empty when turned off.
pub fn label(model: &Model, command: Command) -> String {
    keyboard::format(
        keyboard::binding(&model.store.ui.keybindings, command),
        cfg!(target_os = "macos"),
    )
}

/// A tooltip naming an action and, when it has one, its shortcut.
pub fn hint(model: &Model, text: &str, command: Command) -> String {
    let shortcut = label(model, command);
    if shortcut.is_empty() {
        text.to_owned()
    } else {
        format!("{text} · {shortcut}")
    }
}

//! Key presses in the terms the saved shortcuts use.

use std::rc::Rc;

use gpui_kit::{App, Global, Keystroke, Window};
use verre_client::keyboard::{self, Command, Press};

use crate::model::Model;

pub type Recorder = Rc<dyn Fn(&Press, &mut Window, &mut App)>;

/// A setting recording a shortcut takes every key press until it is done.
#[derive(Default)]
pub struct Capture(pub Option<Recorder>);

impl Global for Capture {}

pub fn press(keystroke: &Keystroke) -> Press {
    let modifiers = keystroke.modifiers;
    let mac = cfg!(target_os = "macos");
    let key = match keystroke.key.as_str() {
        "up" => "arrowup",
        "down" => "arrowdown",
        "left" => "arrowleft",
        "right" => "arrowright",
        other => other,
    };
    Press {
        primary: if mac {
            modifiers.platform
        } else {
            modifiers.control
        },
        // Elsewhere the Windows key never takes part in a shortcut.
        ctrl: if mac {
            modifiers.control
        } else {
            modifiers.platform
        },
        alt: modifiers.alt,
        shift: modifiers.shift,
        key: key.to_owned(),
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

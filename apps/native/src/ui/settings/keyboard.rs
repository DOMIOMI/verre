//! Keyboard: how messages are sent, the remappable shortcuts and the fixed ones.

use std::{collections::HashMap, rc::Rc};

use gpui_kit::component::{Sizable as _, button::Button};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use verre_client::{
    keyboard::{self, COMMANDS, Command, Press, Problem, Recorded},
    prefs::SendKey,
    store::Store,
};

use super::{
    SettingsView,
    parts::{group, kbd, rich_row, row, section_title, select, subtitle},
};
use crate::{
    theme,
    ui::{keys, widgets, widgets::dp},
};

const SEND_KEYS: [(&str, SendKey); 3] = [
    ("enter", SendKey::Enter),
    ("mod-enter-multiline", SendKey::ModEnterMultiline),
    ("mod-enter", SendKey::ModEnter),
];
const MAC: bool = cfg!(target_os = "macos");

#[derive(Default)]
pub(super) struct State {
    recording: Option<Command>,
    /// Why the last attempt for a command was refused, under its row.
    problems: HashMap<Command, Problem>,
}

fn problem_text(store: &Store, problem: Problem) -> String {
    match problem {
        Problem::NeedsModifier => store.trv(
            "settings.shortcutNeedsModifier",
            &[("mod", if MAC { "⌘" } else { "Ctrl" })],
        ),
        Problem::Taken(label) => {
            store.trv("settings.shortcutConflict", &[("command", store.tr(label))])
        }
    }
}

impl SettingsView {
    /// Stops taking key presses, however recording ended.
    pub(super) fn stop_recording(&mut self, cx: &mut Context<Self>) {
        if let Some(command) = self.keyboard.recording.take() {
            self.keyboard.problems.remove(&command);
            cx.set_global(keys::Capture::default());
            cx.notify();
        }
    }

    /// `stop_recording` for a view that is going away.
    pub(super) fn release_recording(&mut self, cx: &mut App) {
        if self.keyboard.recording.take().is_some() {
            cx.set_global(keys::Capture::default());
        }
    }

    fn toggle_recording(&mut self, command: Command, cx: &mut Context<Self>) {
        self.keyboard.problems.remove(&command);
        if self.keyboard.recording == Some(command) {
            self.stop_recording(cx);
        } else {
            self.keyboard.recording = Some(command);
            let view = cx.weak_entity();
            cx.set_global(keys::Capture(Some(Rc::new(move |press, _, cx| {
                let _ = view.update(cx, |this, cx| this.recorded(press, cx));
            }))));
        }
        cx.notify();
    }

    fn recorded(&mut self, press: &Press, cx: &mut Context<Self>) {
        let Some(command) = self.keyboard.recording else {
            return;
        };
        match keyboard::record(command, press, MAC) {
            Recorded::Cancel => self.stop_recording(cx),
            Recorded::TurnOff => {
                self.save_binding(command, "", cx);
                self.stop_recording(cx);
            }
            Recorded::Bind(shortcut) => {
                if self.bind(command, &shortcut, cx) {
                    self.stop_recording(cx);
                }
            }
            Recorded::Wait => {}
        }
    }

    /// Saves `shortcut` for `command` unless something else needs it, which the row then says.
    fn bind(&mut self, command: Command, shortcut: &str, cx: &mut Context<Self>) -> bool {
        let overrides = &self.model.read(cx).store.ui.keybindings;
        if let Some(problem) = keyboard::problem(overrides, command, shortcut) {
            self.keyboard.problems.insert(command, problem);
            cx.notify();
            return false;
        }
        self.save_binding(command, shortcut, cx);
        true
    }

    fn save_binding(&mut self, command: Command, shortcut: &str, cx: &mut Context<Self>) {
        // A refusal is about the bindings as they were.
        self.keyboard.problems.clear();
        let next = keyboard::rebind(&self.model.read(cx).store.ui.keybindings, command, shortcut);
        self.pref("keybindings", json!(next), cx);
        cx.notify();
    }

    fn shortcut_row(&self, command: Command, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let label = SharedString::from(store.tr(command.label()));
        let current = keyboard::binding(&store.ui.keybindings, command).to_owned();
        let recording = self.keyboard.recording == Some(command);
        let off = store.tr("settings.shortcutOff");
        let shown = if current.is_empty() {
            off.to_owned()
        } else {
            keyboard::format(&current, MAC)
        };
        let spoken = format!("{label}: {shown}");
        let text = if recording {
            store.tr("settings.shortcutRecord").to_owned()
        } else {
            shown
        };
        let reset = SharedString::from(store.tr("settings.shortcutReset"));
        let problem = self.keyboard.problems.get(&command).copied();
        let bare = keyboard::Press::parse(&current).is_some_and(|press| press.is_bare());
        let hint = match problem {
            Some(problem) => Some((problem_text(store, problem), true)),
            None => (command == Command::Stop && bare)
                .then(|| (store.tr("keys.stopHint").to_owned(), false)),
        };
        let hint = hint.map(|(hint, refused)| {
            div()
                .when(refused, |d| {
                    d.text_color(theme::color(cx, "errorForeground"))
                })
                .child(hint)
                .into_any_element()
        });
        let primary = theme::color(cx, "primary");
        let color = if recording {
            primary
        } else if current.is_empty() {
            theme::color(cx, "mutedForeground")
        } else {
            theme::color(cx, "foreground")
        };
        let button = Button::new(ElementId::Name(format!("shortcut:{}", command.id()).into()))
            .outline()
            .small()
            .accessibility_label(spoken)
            .when(recording, |b| b.border_color(primary))
            .child(
                div()
                    .min_w(dp(96.))
                    .flex()
                    .justify_center()
                    .text_color(color)
                    .child(text),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_recording(command, cx)));
        let control = div()
            .flex()
            .items_center()
            .gap(dp(4.))
            // Moving on drops a refused choice, as the fields losing focus do.
            .when(problem.is_some() && !recording, |d| {
                d.on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                    this.keyboard.problems.remove(&command);
                    cx.notify();
                }))
            })
            .when(current != command.default_binding(), |d| {
                d.child(
                    widgets::icon_button_xs(
                        ElementId::Name(format!("shortcut-reset:{}", command.id()).into()),
                        "rotate-ccw",
                        reset,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.bind(command, command.default_binding(), cx);
                    })),
                )
            })
            .child(
                div()
                    .child(button)
                    // Pressing anywhere else ends the recording, as losing focus does.
                    .when(recording, |d| {
                        d.on_mouse_down_out(cx.listener(|this, _, _, cx| this.stop_recording(cx)))
                    }),
            )
            .into_any_element();
        rich_row(label, hint, Some(control), cx)
    }

    pub(super) fn keyboard_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let modifier = if MAC { "⌘" } else { "Ctrl" };
        let send_label =
            |name: &str| store.trv(&format!("settings.sendKey.{name}"), &[("mod", modifier)]);
        let send_key = SEND_KEYS
            .iter()
            .find(|(_, key)| *key == store.ui.send_key)
            .map_or("enter", |(name, _)| name);
        let options: Vec<(String, SharedString)> = SEND_KEYS
            .iter()
            .map(|(name, _)| (name.to_string(), send_label(name).into()))
            .collect();
        let current = SharedString::from(send_label(send_key));
        let changed = !store.ui.keybindings.is_empty();
        let [
            title,
            reset_all,
            send_row,
            send_hint,
            shortcuts,
            shortcuts_hint,
            fixed,
            answer,
            jump,
            zoom,
            other_pane,
        ] = [
            "settings.keyboard",
            "settings.shortcutsResetAll",
            "settings.sendKey",
            "settings.sendKeyHint",
            "settings.shortcuts",
            "settings.shortcutsHint",
            "settings.shortcutsFixed",
            "keys.answer",
            "keys.jumpActive",
            "keys.zoom",
            "native.otherPane",
        ]
        .map(t);

        let reset_all = changed.then(|| {
            Button::new("shortcuts-reset-all")
                .outline()
                .small()
                .icon(widgets::lucide("rotate-ccw"))
                .label(reset_all)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.stop_recording(cx);
                    this.keyboard.problems.clear();
                    this.pref("keybindings", json!({}), cx);
                }))
                .into_any_element()
        });
        let send_select = select(
            "send-key",
            current,
            options,
            send_key.to_owned(),
            false,
            |this, name, _, cx| this.pref("sendKey", name, cx),
            cx,
        );
        let rows: Vec<AnyElement> = COMMANDS
            .into_iter()
            .map(|command| self.shortcut_row(command, cx))
            .collect();
        let (alt_digits, zoom_keys) = if MAC {
            ("⌥1–9", "⌘=  ⌘−  ⌘0")
        } else {
            ("Alt+1–9", "Ctrl+=  Ctrl+−  Ctrl+0")
        };
        let built_in = vec![
            row(answer, None, Some(kbd("1–9", cx)), cx),
            row(jump, None, Some(kbd(alt_digits, cx)), cx),
            row(zoom, None, Some(kbd(zoom_keys, cx)), cx),
            row(other_pane, None, Some(kbd("F6", cx)), cx),
        ];
        div()
            .flex()
            .flex_col()
            .child(section_title(title, reset_all))
            .child(group(
                vec![row(send_row, Some(send_hint), Some(send_select), cx)],
                cx,
            ))
            .child(subtitle(shortcuts, false, cx))
            .child(
                div()
                    .mt(dp(-4.))
                    .mb(dp(8.))
                    .text_xs()
                    .text_color(theme::color(cx, "mutedForeground"))
                    .child(shortcuts_hint),
            )
            .child(group(rows, cx))
            .child(subtitle(fixed, false, cx))
            .child(group(built_in, cx))
            .into_any_element()
    }
}

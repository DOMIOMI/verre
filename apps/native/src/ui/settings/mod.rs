//! Settings: the section list beside one section, with the fields that keep their text.

mod about;
mod agents;
mod appearance;
mod general;
mod keyboard;
mod notifications;
mod parts;
mod remote;
mod storage;
mod voice;

use std::collections::HashMap;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;
use verre_client::{
    store::{Route, SettingsSection, Store},
    updates,
};

use super::{chrome, widgets, widgets::dp};
use crate::{autostart, model::Model, theme};

const SECTIONS: [(SettingsSection, &str); 10] = [
    (SettingsSection::General, "sliders-horizontal"),
    (SettingsSection::Threads, "message-square"),
    (SettingsSection::Appearance, "palette"),
    (SettingsSection::Notifications, "bell"),
    (SettingsSection::Keyboard, "keyboard"),
    (SettingsSection::Agents, "bot"),
    (SettingsSection::Voice, "mic"),
    (SettingsSection::Remote, "globe"),
    (SettingsSection::Storage, "hard-drive"),
    (SettingsSection::About, "info"),
];

struct Field {
    input: Entity<InputState>,
    saved: String,
    _subscription: Subscription,
}

pub struct SettingsView {
    model: Entity<Model>,
    section: SettingsSection,
    fields: HashMap<&'static str, Field>,
    custom_days: bool,
    /// A command for the editor was asked for and may not be written yet.
    custom_editor: bool,
    /// Whether Verre starts at sign-in, once the system answers.
    launch_at_login: Option<bool>,
    appearance: appearance::State,
    keyboard: keyboard::State,
    agents: agents::State,
    storage: storage::State,
    voice: voice::State,
    about: about::State,
    remote: remote::State,
    scroll: ScrollHandle,
    _observe: Subscription,
    _activation: Subscription,
}

/// Whether the window may change what the shown computer owns.
fn can_manage(store: &Store) -> bool {
    updates::manages(store.app.as_ref())
}

impl SettingsView {
    pub fn new(
        model: Entity<Model>,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let observe = cx.observe(&model, |_, _, cx| cx.notify());
        // A shortcut being recorded is dropped with the window's focus.
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.stop_recording(cx);
            } else if this.section == SettingsSection::Remote {
                this.focus_remote(cx);
            }
        });
        // Leaving settings drops a theme preview and an unfinished recording.
        cx.on_release(|this: &mut Self, cx| {
            this.release_recording(cx);
            this.keep_draft(cx);
            if this.model.read(cx).theme_preview.is_some() {
                this.model.update(cx, |model, _| model.theme_preview = None);
                theme::apply(&this.model, None, cx);
            }
        })
        .detach();
        let mut this = Self {
            model,
            section,
            fields: HashMap::new(),
            custom_days: false,
            custom_editor: false,
            launch_at_login: None,
            appearance: Default::default(),
            keyboard: Default::default(),
            agents: Default::default(),
            storage: Default::default(),
            voice: Default::default(),
            about: Default::default(),
            remote: Default::default(),
            scroll: ScrollHandle::new(),
            _observe: observe,
            _activation: activation,
        };
        this.enter(window, cx);
        this
    }

    pub fn set_section(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if section != self.section {
            self.section = section;
            self.enter(window, cx);
        }
    }

    /// Each visit starts from the saved values, as a freshly mounted page does.
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_editor(Some(window), cx);
        self.appearance = Default::default();
        self.stop_recording(cx);
        self.keyboard = Default::default();
        self.agents = Default::default();
        self.storage = Default::default();
        self.voice = Default::default();
        self.about = Default::default();
        self.remote = Default::default();
        match self.section {
            SettingsSection::Agents => self.enter_agents(cx),
            SettingsSection::Remote => self.enter_remote(window, cx),
            SettingsSection::Storage => self.act(cx, |store| store.refresh_storage()),
            SettingsSection::Voice => self.act(cx, |store| store.refresh_voice()),
            _ => {}
        }
        self.fields.clear();
        self.custom_editor = false;
        self.custom_days =
            ![7, 14, 30, 0].contains(&self.model.read(cx).store.ui.sidebar_activity_days);
        self.scroll.set_offset(point(px(0.), px(0.)));
        if self.section == SettingsSection::General {
            self.launch_at_login = autostart::is_enabled().ok();
        }
        self.act(cx, |store| store.fetch_settings());
        cx.notify();
    }

    fn act<T>(&self, cx: &mut Context<Self>, action: impl FnOnce(&mut Store) -> T) -> T {
        self.model.update(cx, |model, cx| model.act(cx, action))
    }

    /// Saves a preference of this computer.
    fn pref(&self, key: &'static str, value: impl Into<Value>, cx: &mut Context<Self>) {
        let value = value.into();
        self.act(cx, |store| store.save_pref(key, value, false));
    }

    /// Changes settings the core keeps.
    fn patch(&self, patch: Value, cx: &mut Context<Self>) {
        self.act(cx, |store| store.update_settings(patch, |_, _| {}));
    }

    /// The text field `key`, showing `saved` until the user types; it commits on Enter or when
    /// the focus leaves.
    fn field(
        &mut self,
        key: &'static str,
        saved: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(field) = self.fields.get_mut(key) {
            let focused = field.input.read(cx).focus_handle(cx).is_focused(window);
            if field.saved != saved && !focused {
                field.saved = saved.clone();
                field
                    .input
                    .update(cx, |input, cx| input.set_value(saved, window, cx));
            }
            return field.input.clone();
        }
        let input = cx.new(|cx| InputState::new(window, cx).default_value(saved.clone()));
        let subscription =
            cx.subscribe_in(&input, window, move |this, input, event, window, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let value = input.read(cx).value().to_string();
                    this.commit(key, value, window, cx);
                }
            });
        self.fields.insert(
            key,
            Field {
                input: input.clone(),
                saved,
                _subscription: subscription,
            },
        );
        input
    }

    /// Shows the saved value again, for input that was refused or reformatted.
    fn reset_field(
        &mut self,
        key: &str,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(field) = self.fields.get_mut(key) {
            field.saved = value.clone();
            field
                .input
                .update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    fn commit(&mut self, key: &str, value: String, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            "idle" => self.commit_idle(value, window, cx),
            "editor-command" => self.commit_editor(value, window, cx),
            "days" => self.commit_days(value, window, cx),
            "font-size" => self.commit_font_size(value, window, cx),
            _ => self.commit_voice(key, value, window, cx),
        }
    }

    fn nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let store = &self.model.read(cx).store;
        let items: Vec<_> = SECTIONS
            .iter()
            .map(|(section, icon)| {
                (
                    *section,
                    *icon,
                    store.tr(&format!("settings.{}", section.name())),
                )
            })
            .collect();
        let muted = theme::color(cx, "mutedForeground");
        let offered = store.offered_update().is_some();
        let dot = theme::color(cx, "primary");
        let accent = theme::color(cx, "accent");
        let foreground = theme::color(cx, "foreground");
        div()
            .w(dp(208.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(dp(4.))
            .px(dp(12.))
            .children(items.into_iter().map(|(section, icon, label)| {
                let current = section == self.section;
                div()
                    .id(section.name())
                    .role(Role::Tab)
                    .aria_label(SharedString::from(label.to_owned()))
                    .aria_selected(current)
                    .tab_index(0)
                    .focus_visible(move |s| s.bg(accent))
                    .h(dp(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(dp(10.))
                    .px(dp(10.))
                    .rounded(dp(6.))
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .text_color(foreground.opacity(if current { 1. } else { 0.8 }))
                    .when(current, |d| d.bg(accent))
                    .hover(move |style| style.bg(accent).text_color(foreground))
                    .child(widgets::icon(icon, 16., muted))
                    .child(div().truncate().child(label))
                    .when(section == SettingsSection::About && offered, |d| {
                        d.child(div().ml_auto().size(dp(6.)).rounded_full().bg(dot))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.act(cx, |store| store.navigate(Route::Settings(section), true))
                    }))
            }))
    }

    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.section {
            SettingsSection::General => self.general(window, cx),
            SettingsSection::Threads => self.threads(window, cx),
            SettingsSection::Appearance => self.appearance_page(window, cx),
            SettingsSection::Notifications => self.notifications(cx),
            SettingsSection::Keyboard => self.keyboard_page(cx),
            SettingsSection::Agents => self.agents_page(window, cx),
            SettingsSection::Storage => self.storage_page(cx),
            SettingsSection::Voice => self.voice_page(window, cx),
            SettingsSection::About => self.about_page(window, cx),
            SettingsSection::Remote => self.remote_page(cx),
        }
    }
}

impl SettingsView {
    /// While another host is shown, says whose settings a section holds. The sections left out
    /// hold both kinds and mark the rows that belong to the host.
    fn host_banner(&self, cx: &App) -> Option<Div> {
        use SettingsSection::{
            Agents, Appearance, Keyboard, Notifications, Remote, Storage, Voice,
        };
        let store = &self.model.read(cx).store;
        let host = store.shown_host_name()?;
        let key = match self.section {
            Agents | Storage => "host.settingsHost",
            Appearance | Notifications | Keyboard | Voice | Remote => "host.settingsDevice",
            _ => return None,
        };
        Some(
            div()
                .mb(dp(16.))
                .px(dp(12.))
                .py(dp(8.))
                .rounded(dp(8.))
                .bg(theme::color(cx, "info").opacity(0.08))
                .text_xs()
                .text_color(theme::color(cx, "infoForeground"))
                .child(store.trv(key, &[("host", host)])),
        )
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.page(window, cx);
        let model = self.model.read(cx);
        let title = model.store.tr("settings.title");
        let header = chrome::drag_region(
            div()
                .h(dp(chrome::TOPBAR))
                .flex_none()
                .flex()
                .items_center()
                .gap(dp(8.))
                .pl(dp(20. + chrome::start_inset(model, window)))
                .pr(dp(chrome::end_inset(chrome::Slot::Main, model))),
        )
        .children(chrome::expand_button(&self.model, cx))
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title));
        let banner = self.host_banner(cx);
        let content = div()
            .id("settings-scroll")
            .flex_1()
            .h_full()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .w_full()
                    .max_w(dp(672.))
                    .mx_auto()
                    .px(dp(20.))
                    .pb(dp(64.))
                    .children(banner)
                    .child(page),
            );
        let editor = self.editor_panel(cx);
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.appearance_editing() {
                    this.close_editor(Some(window), cx);
                    cx.stop_propagation();
                }
            }))
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.nav(cx))
                    .child(content),
            )
            .children(editor)
    }
}

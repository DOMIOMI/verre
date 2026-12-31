//! General and Threads.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use verre_client::{
    checks::bounded_number,
    format::wait,
    prefs::{BypassScope, LOCALE_LABELS, LOCALES, SidebarOrder},
    store::Store,
};

use super::{
    SettingsView, can_manage,
    parts::{
        group, note, row, section_title, segmented, segmented_disabled, select, subtitle, switch,
    },
};
use crate::{
    autostart, theme,
    ui::{hosts, widgets::dp},
};

const EDITORS: [&str; 5] = ["auto", "cursor", "code", "zed", "system"];
/// The menu entry for a command of the user's own.
const CUSTOM_EDITOR: &str = "custom";
/// A year; the setting is a 32-bit count of minutes.
const MAX_IDLE_MINUTES: u32 = 525_600;

impl SettingsView {
    pub(super) fn commit_idle(
        &mut self,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = &self.model.read(cx).store;
        let Some(saved) = store.settings.as_ref().map(|s| s.idle_release_minutes) else {
            return;
        };
        let minutes = bounded_number(&value, 0, MAX_IDLE_MINUTES).unwrap_or(saved);
        if minutes != saved {
            self.patch(json!({ "idleReleaseMinutes": minutes }), cx);
        }
        self.reset_field("idle", minutes.to_string(), window, cx);
    }

    /// An emptied command goes back to finding an editor.
    pub(super) fn commit_editor(
        &mut self,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = value.trim();
        let settings = self.model.read(cx).store.settings.as_ref();
        let Some(saved) = settings.map(|s| custom_editor(s.external_editor.as_deref())) else {
            return;
        };
        // Leaving the field as it was, also empty, keeps it there to be filled in.
        if command != saved.unwrap_or_default() {
            let value = (!command.is_empty()).then_some(command);
            self.patch(json!({ "externalEditor": value }), cx);
            self.custom_editor = custom_editor(Some(command)).is_some_and(|name| !name.is_empty());
        }
        self.reset_field("editor-command", command.to_owned(), window, cx);
        cx.notify();
    }

    pub(super) fn commit_days(
        &mut self,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = self.model.read(cx).store.ui.sidebar_activity_days;
        let days = bounded_number(&value, 1, 3650).unwrap_or(saved);
        if days != saved {
            self.pref("sidebarActivityDays", days, cx);
        }
        self.reset_field("days", days.to_string(), window, cx);
    }
    pub(super) fn general(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let language = store.ui.language.clone();
        let settings = store.settings.clone();
        let remote = store.remote_device();
        let manage = can_manage(store);
        let (general, language_label, host_only) = (
            t("settings.general"),
            t("settings.language"),
            t("settings.hostOnly"),
        );
        let (editor_label, editor_hint) = (
            t("settings.externalEditor"),
            t("settings.externalEditorHint"),
        );
        let (command_label, command_hint) =
            (t("settings.editorCommand"), t("settings.editorCommandHint"));
        let (idle_label, idle_hint) = (t("settings.idleRelease"), t("settings.idleReleaseHint"));
        let system = t("settings.languageSystem");
        let idle_row = hosts::row_label(idle_label.clone(), store, cx);
        let editors: Vec<(String, SharedString)> = EDITORS
            .iter()
            .chain([&CUSTOM_EDITOR])
            .map(|id| (id.to_string(), t(&format!("settings.editor.{id}"))))
            .collect();
        let languages: Vec<(String, SharedString)> =
            std::iter::once(("system".to_owned(), system.clone()))
                .chain(
                    LOCALES
                        .iter()
                        .zip(LOCALE_LABELS)
                        .map(|(code, label)| (code.to_string(), label.into())),
                )
                .collect();
        let current_language = languages
            .iter()
            .find(|(code, _)| *code == language)
            .map_or_else(|| system.clone(), |(_, label)| label.clone());

        let language_select = select(
            "language",
            current_language,
            languages,
            language,
            false,
            |this, code, _, cx| this.pref("language", code, cx),
            cx,
        );
        let saved_editor = settings.as_ref().and_then(|s| s.external_editor.clone());
        let command = custom_editor(saved_editor.as_deref()).map(str::to_owned);
        let custom = self.custom_editor || command.is_some();
        let editor = if custom {
            CUSTOM_EDITOR.to_owned()
        } else {
            saved_editor.unwrap_or_else(|| "auto".into())
        };
        let editor_name = editors
            .iter()
            .find(|(id, _)| *id == editor)
            .map(|(_, label)| label.clone())
            .unwrap_or_default();
        let editor_select = select(
            "editor",
            editor_name,
            editors,
            editor,
            remote || settings.is_none(),
            |this, id, window, cx| {
                this.custom_editor = id == CUSTOM_EDITOR;
                if this.custom_editor {
                    cx.notify();
                    return;
                }
                let value = if id == "auto" { json!(null) } else { json!(id) };
                this.patch(json!({ "externalEditor": value }), cx);
                this.reset_field("editor-command", String::new(), window, cx);
            },
            cx,
        );
        let command_row = custom.then(|| {
            let input = self.field("editor-command", command.unwrap_or_default(), window, cx);
            let control = div()
                .w(dp(280.))
                .child(
                    Input::new(&input)
                        .aria_label(command_label.clone())
                        .disabled(remote || settings.is_none()),
                )
                .into_any_element();
            row(command_label, Some(command_hint), Some(control), cx)
        });
        let idle = settings
            .as_ref()
            .map(|s| s.idle_release_minutes.to_string())
            .unwrap_or_default();
        let idle = self.field("idle", idle, window, cx);
        let idle = div()
            .w(dp(96.))
            .child(
                Input::new(&idle)
                    .aria_label(idle_label)
                    .disabled(!manage || settings.is_none()),
            )
            .into_any_element();
        let mut page = div()
            .flex()
            .flex_col()
            .child(section_title(general, None))
            .child(group(
                vec![row(language_label, None, Some(language_select), cx)],
                cx,
            ));
        if !manage {
            page = page.child(note(host_only, cx));
        }
        page = page.child(
            group(
                std::iter::once(row(
                    editor_label,
                    Some(editor_hint),
                    Some(editor_select),
                    cx,
                ))
                .chain(command_row)
                .chain([row(idle_row, Some(idle_hint), Some(idle), cx)])
                .collect(),
                cx,
            )
            .when(manage, |d| d.mt(dp(16.))),
        );
        if !remote {
            let background = self.background_rows(cx);
            let title = self.model.read(cx).store.tr("settings.background");
            page = page
                .child(subtitle(title, false, cx))
                .child(group(background, cx));
        }
        page.into_any_element()
    }

    fn background_rows(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let (login, login_hint) = (t("settings.launchAtLogin"), t("settings.launchAtLoginHint"));
        let (tray, tray_hint) = (t("settings.keepRunning"), t("settings.keepRunningHint"));
        let close_to_tray = store.settings.as_ref().map(|s| s.close_to_tray);
        let mut rows = Vec::new();
        // Shown only once the system answers.
        if let Some(enabled) = self.launch_at_login {
            let control = switch(
                "launch-at-login",
                login.clone(),
                enabled,
                false,
                |this, on, cx| {
                    match autostart::set_enabled(on) {
                        Ok(enabled) => this.launch_at_login = Some(enabled),
                        Err(error) => this.act(cx, |store| store.toast_error(error)),
                    }
                    cx.notify();
                },
                cx,
            );
            rows.push(row(login, Some(login_hint), Some(control), cx));
        }
        let control = switch(
            "close-to-tray",
            tray.clone(),
            close_to_tray.unwrap_or(false),
            close_to_tray.is_none(),
            |this, on, cx| this.patch(json!({ "closeToTray": on }), cx),
            cx,
        );
        rows.push(row(tray, Some(tray_hint), Some(control), cx));
        rows
    }

    pub(super) fn threads(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let store: &Store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let ui = &store.ui;
        let limits = if !ui.composer_show_limits {
            "off"
        } else if ui.usage_shows_used {
            "used"
        } else {
            "remaining"
        };
        let show_context = ui.composer_show_context;
        let order = match ui.sidebar_order {
            SidebarOrder::Projects => "projects",
            SidebarOrder::QuickChats => "quickChats",
        };
        let days = ui.sidebar_activity_days;
        let hide_disabled = ui.hide_disabled_agent_history;
        let bypass = match ui.bypass_memory_scope {
            BypassScope::Project => "project",
            BypassScope::Global => "global",
        };
        let capable: Vec<&str> = store
            .agents
            .iter()
            .filter(|a| a.installed && a.capabilities.session_management.auto_title)
            .map(|a| a.name.as_str())
            .collect();
        let capable = capable.join(", ");
        let auto_title = store.settings.as_ref().map(|s| s.auto_title);
        let manage = can_manage(store);
        let (title_label, title_hint) = if capable.is_empty() {
            (t("settings.autoTitle"), t("settings.autoTitleNone"))
        } else {
            let vars = [("agents", capable.as_str())];
            (
                store.trv("settings.autoTitleFor", &vars).into(),
                store.trv("settings.autoTitleHint", &vars).into(),
            )
        };
        let no_agent = capable.is_empty();
        let title_row = hosts::row_label(title_label.clone(), store, cx);
        // A host from before this setting reads as its default; its agents say nothing of allowing.
        let auto_deny = store
            .settings
            .as_ref()
            .filter(|_| store.agents.iter().any(|a| a.capabilities.auto_allow))
            .map(|s| s.auto_deny_seconds);
        let waits: Vec<(&'static str, SharedString)> =
            [("30", 30), ("60", 60), ("120", 120), ("300", 300)]
                .map(|(value, seconds)| {
                    (
                        value,
                        wait(seconds, |key, vars| store.trv(key, vars)).into(),
                    )
                })
                .into();
        let day_options: Vec<(&'static str, SharedString)> = [("7", 7), ("14", 14), ("30", 30)]
            .into_iter()
            .map(|(value, n)| {
                let label = store.trv("settings.activityDays", &[("n", &n.to_string())]);
                (value, SharedString::from(label))
            })
            .chain([
                ("0", t("settings.activityAll")),
                ("custom", t("settings.activityCustom")),
            ])
            .collect();
        let labels = [
            "settings.threads",
            "settings.usageLimits",
            "settings.composerShowLimits",
            "settings.composerShowLimitsHint",
            "settings.usageDisplay.off",
            "settings.usageDisplay.remaining",
            "settings.usageDisplay.used",
            "settings.composerShowContext",
            "settings.sidebarHistory",
            "settings.sidebarOrder",
            "settings.sidebarOrder.projects",
            "settings.sidebarOrder.quickChats",
            "settings.activityWindow",
            "settings.activityWindowHint",
            "settings.activityDaysUnit",
            "settings.hideDisabledHistory",
            "settings.hideDisabledHistoryHint",
            "settings.titles",
            "settings.permissions",
            "settings.autoDenyWait",
            "settings.autoDenyWaitHint",
            "settings.bypassMemory",
            "settings.bypassMemoryHint",
            "settings.bypassMemory.project",
            "settings.bypassMemory.global",
        ]
        .map(t);
        let [
            page_title,
            usage_title,
            limits_label,
            limits_hint,
            off,
            remaining,
            used,
            context_label,
            history_title,
            order_label,
            order_projects,
            order_quick,
            window_label,
            window_hint,
            days_unit,
            hide_label,
            hide_hint,
            titles_title,
            permissions_title,
            wait_label,
            wait_hint,
            bypass_label,
            bypass_hint,
            bypass_project,
            bypass_global,
        ] = labels;

        let limits_control = segmented(
            "limits",
            vec![("off", off), ("remaining", remaining), ("used", used)],
            limits,
            |this, value, _, cx| {
                this.pref("composerShowLimits", value != "off", cx);
                if value != "off" {
                    this.pref("usageDisplay", value, cx);
                }
            },
            cx,
        );
        let context_control = switch(
            "show-context",
            context_label.clone(),
            show_context,
            false,
            |this, on, cx| this.pref("composerShowContext", on, cx),
            cx,
        );
        let order_control = segmented(
            "order",
            vec![("projects", order_projects), ("quickChats", order_quick)],
            order,
            |this, value, _, cx| this.pref("sidebarOrder", value, cx),
            cx,
        );
        let selected_days = if self.custom_days {
            "custom".to_owned()
        } else {
            days.to_string()
        };
        let days_choice = segmented(
            "days",
            day_options,
            &selected_days,
            |this, value, _, cx| match value.parse::<u32>() {
                Ok(days) => {
                    this.custom_days = false;
                    this.pref("sidebarActivityDays", days, cx);
                }
                Err(_) => {
                    this.custom_days = true;
                    cx.notify();
                }
            },
            cx,
        );
        let custom = self.custom_days.then(|| {
            let input = self.field("days", days.to_string(), window, cx);
            div()
                .flex()
                .items_center()
                .gap(dp(6.))
                .text_xs()
                .text_color(theme::color(cx, "mutedForeground"))
                .child(div().w(dp(72.)).child(Input::new(&input)))
                .child(days_unit)
        });
        let days_control = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(dp(8.))
            .children(custom)
            .child(days_choice)
            .into_any_element();
        let hide_control = switch(
            "hide-disabled",
            hide_label.clone(),
            hide_disabled,
            false,
            |this, on, cx| this.pref("hideDisabledAgentHistory", on, cx),
            cx,
        );
        let title_control = switch(
            "auto-title",
            title_label.clone(),
            auto_title.unwrap_or(false),
            // With no capable agent it can still be turned off.
            auto_title.is_none() || !manage || (no_agent && auto_title != Some(true)),
            |this, on, cx| this.patch(json!({ "autoTitle": on }), cx),
            cx,
        );
        let wait_row = hosts::row_label(wait_label, &self.model.read(cx).store, cx);
        let wait_control = segmented_disabled(
            "auto-deny-wait",
            waits,
            &auto_deny
                .map(|seconds| seconds.to_string())
                .unwrap_or_default(),
            !manage || auto_deny.is_none(),
            |this, value, _, cx| {
                if let Ok(seconds) = value.parse::<u32>() {
                    this.patch(json!({ "autoDenySeconds": seconds }), cx);
                }
            },
            cx,
        );
        let bypass_control = segmented(
            "bypass",
            vec![("project", bypass_project), ("global", bypass_global)],
            bypass,
            |this, value, _, cx| this.pref("bypassMemoryScope", value, cx),
            cx,
        );
        div()
            .flex()
            .flex_col()
            .child(section_title(page_title, None))
            .child(subtitle(usage_title, true, cx))
            .child(group(
                vec![
                    row(limits_label, Some(limits_hint), Some(limits_control), cx),
                    row(context_label, None, Some(context_control), cx),
                ],
                cx,
            ))
            .child(subtitle(history_title, false, cx))
            .child(group(
                vec![
                    row(order_label, None, Some(order_control), cx),
                    row(window_label, Some(window_hint), Some(days_control), cx),
                    row(hide_label, Some(hide_hint), Some(hide_control), cx),
                ],
                cx,
            ))
            .child(subtitle(titles_title, false, cx))
            .child(group(
                vec![row(title_row, Some(title_hint), Some(title_control), cx)],
                cx,
            ))
            .child(subtitle(permissions_title, false, cx))
            .child(group(
                vec![
                    row(wait_row, Some(wait_hint), Some(wait_control), cx),
                    row(bypass_label, Some(bypass_hint), Some(bypass_control), cx),
                ],
                cx,
            ))
            .into_any_element()
    }
}

/// The command in the editor setting, when it names none of the listed editors.
fn custom_editor(setting: Option<&str>) -> Option<&str> {
    setting.filter(|editor| !EDITORS.contains(editor))
}

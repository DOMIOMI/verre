//! Notifications: alert style and sound, the events that alert, and the taskbar badge.
//! Push to a paired device's browser has no desktop counterpart.

use gpui_kit::component::{Sizable as _, button::Button};
use gpui_kit::*;
use serde_json::{Value, json};
use verre_client::{notify, thread_state::NotificationKind};
use verre_proto::rpc::{BadgeClearMode, BadgeScope, NotificationMode, NotificationSound};

use super::{
    SettingsView, can_manage,
    parts::{group, row, section_title, segmented_disabled, select, subtitle, switch},
};
use crate::{
    desktop::{self, chime},
    ui::{widgets, widgets::dp},
};

const MODES: [(&str, NotificationMode); 4] = [
    ("off", NotificationMode::Off),
    ("notifications", NotificationMode::Notifications),
    ("sound", NotificationMode::Sound),
    (
        "notifications_and_sound",
        NotificationMode::NotificationsAndSound,
    ),
];
const SOUNDS: [(&str, NotificationSound); 3] = [
    ("glass", NotificationSound::Glass),
    ("classic", NotificationSound::Classic),
    ("marimba", NotificationSound::Marimba),
];

fn name_of<T: PartialEq + Copy>(names: &[(&'static str, T)], value: T) -> &'static str {
    names
        .iter()
        .find(|(_, known)| *known == value)
        .map_or("", |(name, _)| name)
}

impl SettingsView {
    fn patch_notifications(&self, patch: Value, cx: &mut Context<Self>) {
        self.patch(json!({ "notifications": patch }), cx);
    }

    /// Plays the "done" chime, saying so if the device could not. `confirm` also says when it
    /// started.
    fn play_sample(&self, sound: NotificationSound, confirm: bool, cx: &mut Context<Self>) {
        let outcome = chime::play(NotificationKind::Complete, sound);
        cx.spawn(async move |this, cx| {
            let Ok(outcome) = outcome.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.act(cx, |store| match outcome {
                    chime::Played::Failed => {
                        let text = store.tr("settings.notificationsTestSoundFailed");
                        store.toast_error(text);
                    }
                    chime::Played::Scheduled if confirm => {
                        let text = store.tr("settings.notificationsTestSound");
                        store.toast_success(text);
                    }
                    _ => {}
                })
            });
        })
        .detach();
    }

    fn test_alert(&mut self, cx: &mut Context<Self>) {
        let store = &self.model.read(cx).store;
        let notif = store.notification_settings();
        let remote = store.app.as_ref().is_some_and(|app| app.remote_client);
        if notif.mode == NotificationMode::Off {
            self.act(cx, |store| {
                let text = store.tr("settings.notificationsTestOff");
                store.toast_info(text);
            });
            return;
        }
        if notify::has_sound(notif.mode) {
            let sound_only = notif.mode == NotificationMode::Sound;
            self.play_sample(notif.sound, sound_only, cx);
        }
        if !notify::has_popup(notif.mode) {
            return;
        }
        if remote {
            self.act(cx, |store| {
                let text = store.tr("settings.notificationsTestHost");
                store.toast_info(text);
            });
            return;
        }
        let shown = desktop::test_popup(&self.model, cx);
        cx.spawn(async move |this, cx| {
            let Ok(Err(error)) = shown.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.act(cx, |store| store.toast_error(error.message))
            });
        })
        .detach();
    }

    pub(super) fn notifications(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let notif = store.notification_settings();
        let disabled = !can_manage(store) || store.settings.is_none();
        let off = notif.mode == NotificationMode::Off;
        let sounds = notify::has_sound(notif.mode);
        let mode = name_of(&MODES, notif.mode);
        let sound = name_of(&SOUNDS, notif.sound);
        let modes: Vec<(String, SharedString)> = MODES
            .iter()
            .map(|(name, _)| {
                (
                    name.to_string(),
                    t(&format!("settings.notificationsMode.{name}")),
                )
            })
            .collect();
        let sound_names: Vec<(String, SharedString)> = SOUNDS
            .iter()
            .map(|(name, _)| {
                (
                    name.to_string(),
                    t(&format!("settings.notificationsSound.{name}")),
                )
            })
            .collect();
        let mode_label = t(&format!("settings.notificationsMode.{mode}"));
        let sound_label = t(&format!("settings.notificationsSound.{sound}"));
        let scope = match notif.badge_scope {
            BadgeScope::Attention => "attention",
            BadgeScope::NeedsInput => "needs_input",
        };
        let clear = match notif.badge_clear {
            BadgeClearMode::OnThreadOpen => "on_thread_open",
            BadgeClearMode::OnWindowFocus => "on_window_focus",
        };
        let scopes = vec![
            ("attention", t("settings.notificationsBadgeScope.attention")),
            (
                "needs_input",
                t("settings.notificationsBadgeScope.needs_input"),
            ),
        ];
        let clears = vec![
            (
                "on_thread_open",
                t("settings.notificationsBadgeClear.on_thread_open"),
            ),
            (
                "on_window_focus",
                t("settings.notificationsBadgeClear.on_window_focus"),
            ),
        ];
        let [
            title,
            test,
            mode_row,
            hint,
            sound_row,
            background,
            background_hint,
            events,
            on_complete,
            on_input,
            on_error,
            badge_group,
            badge,
            badge_hint,
            badge_scope,
            badge_clear,
        ] = [
            "settings.notifications",
            "settings.notificationsTest",
            "settings.notificationsMode",
            "settings.notificationsHint",
            "settings.notificationsSound",
            "settings.notificationsBackgroundOnly",
            "settings.notificationsBackgroundOnlyHint",
            "settings.notificationsEvents",
            "settings.notificationsOnComplete",
            "settings.notificationsOnInput",
            "settings.notificationsOnError",
            "settings.notificationsBadgeGroup",
            "settings.notificationsBadge",
            "settings.notificationsBadgeHint",
            "settings.notificationsBadgeScope",
            "settings.notificationsBadgeClear",
        ]
        .map(t);

        let test_button = Button::new("notifications-test")
            .outline()
            .small()
            .icon(widgets::lucide("bell"))
            .label(test)
            .on_click(cx.listener(|this, _, _, cx| this.test_alert(cx)))
            .into_any_element();
        let mode_select = select(
            "alert-style",
            mode_label,
            modes,
            mode.to_owned(),
            disabled,
            |this, name, _, cx| this.patch_notifications(json!({ "mode": name }), cx),
            cx,
        );
        let mut alerts = vec![row(mode_row, Some(hint), Some(mode_select), cx)];
        if sounds {
            let sound_select = select(
                "alert-sound",
                sound_label,
                sound_names,
                sound.to_owned(),
                disabled,
                |this, name, _, cx| {
                    if let Some((_, sound)) = SOUNDS.iter().find(|(known, _)| *known == name) {
                        this.play_sample(*sound, false, cx);
                    }
                    this.patch_notifications(json!({ "sound": name }), cx);
                },
                cx,
            );
            alerts.push(row(sound_row, None, Some(sound_select), cx));
        }
        if !off {
            let control = switch(
                "background-only",
                background.clone(),
                notif.background_only,
                disabled,
                |this, on, cx| this.patch_notifications(json!({ "backgroundOnly": on }), cx),
                cx,
            );
            alerts.push(row(background, Some(background_hint), Some(control), cx));
        }
        let mut page = div()
            .flex()
            .flex_col()
            .child(section_title(title, Some(test_button)))
            .child(group(alerts, cx));
        if !off {
            let complete = switch(
                "on-complete",
                on_complete.clone(),
                notif.on_complete,
                disabled,
                |this, on, cx| this.patch_notifications(json!({ "onComplete": on }), cx),
                cx,
            );
            let input = switch(
                "on-input",
                on_input.clone(),
                notif.on_input,
                disabled,
                |this, on, cx| this.patch_notifications(json!({ "onInput": on }), cx),
                cx,
            );
            let error = switch(
                "on-error",
                on_error.clone(),
                notif.on_error,
                disabled,
                |this, on, cx| this.patch_notifications(json!({ "onError": on }), cx),
                cx,
            );
            page = page.child(subtitle(events, false, cx)).child(group(
                vec![
                    row(on_complete, None, Some(complete), cx),
                    row(on_input, None, Some(input), cx),
                    row(on_error, None, Some(error), cx),
                ],
                cx,
            ));
        }
        let badge_switch = switch(
            "badge-count",
            badge.clone(),
            notif.badge_enabled,
            disabled,
            |this, on, cx| this.patch_notifications(json!({ "badgeEnabled": on }), cx),
            cx,
        );
        let mut rows = vec![row(badge, Some(badge_hint), Some(badge_switch), cx)];
        if notif.badge_enabled {
            let scope_control = segmented_disabled(
                "badge-scope",
                scopes,
                scope,
                disabled,
                |this, value, _, cx| this.patch_notifications(json!({ "badgeScope": value }), cx),
                cx,
            );
            let clear_control = segmented_disabled(
                "badge-clear",
                clears,
                clear,
                disabled,
                |this, value, _, cx| this.patch_notifications(json!({ "badgeClear": value }), cx),
                cx,
            );
            rows.push(row(badge_scope, None, Some(scope_control), cx));
            rows.push(row(badge_clear, None, Some(clear_control), cx));
        }
        page.child(subtitle(badge_group, false, cx))
            .child(group(rows, cx))
            .pb(dp(8.))
            .into_any_element()
    }
}

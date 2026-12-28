//! About: the version and machine, and this computer's updates. Another host's rows wait for
//! the native app to show other hosts.

use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::*;
use serde_json::json;
use verre_client::{
    markdown::Files,
    updates::{self, Status},
};

use super::{
    SettingsView,
    parts::{group, row, section_title, switch},
};
use crate::{
    theme,
    ui::{
        dialogs, markdown,
        markdown::{Links, MarkdownCache, Source},
        rows, widgets,
        widgets::dp,
    },
};

#[derive(Default)]
pub(super) struct State {
    /// The active-work question is on screen.
    asking: bool,
    /// The automatic update switch is being saved.
    saving: bool,
    notes: MarkdownCache,
}

fn value(text: String, cx: &App) -> Option<AnyElement> {
    Some(
        div()
            .font_family(rows::mono(cx))
            .text_xs()
            .text_color(theme::color(cx, "mutedForeground"))
            .child(text)
            .into_any_element(),
    )
}

impl SettingsView {
    fn set_automatic(&mut self, on: bool, cx: &mut Context<Self>) {
        self.about.saving = true;
        cx.notify();
        let (sender, saved) = tokio::sync::oneshot::channel();
        self.act(cx, |store| {
            store.update_settings(json!({ "autoUpdate": on }), move |_, _| {
                let _ = sender.send(());
            })
        });
        cx.spawn(async move |this, cx| {
            let _ = saved.await;
            let _ = this.update(cx, |this, cx| {
                this.about.saving = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks before an update stops running work.
    fn ask_to_stop_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = &self.model.read(cx).store;
        if !store.updates.confirm || self.about.asking {
            return;
        }
        self.about.asking = true;
        let title = store.tr("update.activeWorkTitle").to_owned();
        let body = store.tr("update.activeWorkBody").to_owned();
        let (cancel, stop) = (
            store.tr("common.cancel"),
            store.tr("update.activeWorkConfirm"),
        );
        let (model, view) = (self.model.clone(), cx.weak_entity());
        // Dialogs open outside of rendering.
        window.defer(cx, move |window, cx| {
            let closing = model.clone();
            dialogs::confirm_closing(
                title,
                body,
                cancel,
                stop,
                true,
                window,
                cx,
                move |_, cx| {
                    model.update(cx, |model, cx| {
                        model.act(cx, |store| store.install_update(true))
                    });
                },
                move |cx| {
                    closing.update(cx, |model, cx| {
                        model.act(cx, |store| store.dismiss_update_confirm())
                    });
                    let _ = view.update(cx, |this, _| this.about.asking = false);
                },
            );
        });
    }

    fn update_rows(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let info = store.device.as_ref();
        let state = &store.updates;
        let manages = updates::manages(info);
        let installable = state.installable(info);
        let version = state.new_version().map(str::to_owned);
        let status: SharedString = match state.status(info) {
            Status::Failed(error) => error.to_owned().into(),
            Status::Restarting => t("update.restarting"),
            Status::Installing => t("update.installing"),
            Status::Downloading(percent) => store
                .trv("update.downloading", &[("percent", &percent.to_string())])
                .into(),
            Status::NotChecked => t("update.notChecked"),
            Status::UpToDate => t("update.upToDate"),
            Status::Available {
                version,
                installable,
                manages,
            } => {
                let available = store.trv("update.available", &[("version", version)]);
                if installable {
                    available.into()
                } else {
                    let why = store.tr(if manages {
                        "update.installThere"
                    } else {
                        "update.needsManage"
                    });
                    format!("{available} · {why}").into()
                }
            }
        };
        let downloading = state.installing
            && state
                .progress
                .as_ref()
                .is_some_and(|p| p.stage == "downloading");
        let percent = state.percent();
        let (checking, installing) = (state.checking, state.installing);
        let auto = state
            .check
            .as_ref()
            .is_some_and(|check| check.can_auto_install);
        let release = state
            .check
            .clone()
            .filter(|check| check.notes.is_some() || check.release_url.is_some());
        let automatic = info
            .is_some_and(|info| info.self_update)
            .then(|| store.device_settings.as_ref().map(|s| s.auto_update));
        let [
            title,
            check,
            checking_label,
            install,
            page,
            view_release,
            automatic_label,
            automatic_hint,
        ] = [
            "update.title",
            "update.check",
            "update.checking",
            "update.installRestart",
            "update.downloadPage",
            "update.viewRelease",
            "update.automatic",
            "update.automaticHint",
        ]
        .map(t);
        let whats_new = version.as_ref().map(|version| {
            SharedString::from(store.trv("update.whatsNew", &[("version", &format!("v{version}"))]))
        });

        let check_button = Button::new("update-check")
            .outline()
            .small()
            .icon(widgets::lucide("refresh-cw"))
            .label(if checking { checking_label } else { check })
            .loading(checking)
            .disabled(checking || installing)
            .on_click(cx.listener(|this, _, _, cx| this.act(cx, |store| store.check_update())));
        let install_button = installable.then(|| {
            Button::new("update-install")
                .primary()
                .small()
                .icon(widgets::lucide("download"))
                .label(if auto { install } else { page })
                .loading(installing)
                .disabled(installing)
                .on_click(
                    cx.listener(|this, _, _, cx| this.act(cx, |store| store.install_update(false))),
                )
        });
        let control = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap(dp(8.))
            .child(check_button)
            .children(install_button)
            .into_any_element();
        let mut entries = vec![row(title, Some(status), Some(control), cx)];
        if downloading {
            entries.push(
                div()
                    .px(dp(16.))
                    .py(dp(10.))
                    .child(
                        div()
                            .w_full()
                            .h(dp(6.))
                            .rounded_full()
                            .overflow_hidden()
                            .bg(theme::color(cx, "muted"))
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(percent as f32 / 100.))
                                    .bg(theme::color(cx, "primary")),
                            ),
                    )
                    .into_any_element(),
            );
        }
        if let (Some(release), Some(whats_new)) = (release, whats_new) {
            let muted = theme::color(cx, "mutedForeground");
            let foreground = theme::color(cx, "foreground");
            let link = release.release_url.map(|url| {
                div()
                    .id("view-release")
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(dp(4.))
                    .text_xs()
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(foreground).underline())
                    .child(view_release)
                    .child(widgets::icon("external-link", 12., muted))
                    .on_click(move |_, _, cx| markdown::open_link(&url, cx))
            });
            let notes = release.notes.map(|notes| {
                // Release notes are not the user's own thread: no file links.
                let source = Source {
                    agent: false,
                    files: Files::Off,
                };
                let parsed = self.about.notes.parsed("release-notes", &notes, source, cx);
                let links = Links {
                    model: self.model.clone(),
                    cwd: None,
                };
                div()
                    .id("release-notes")
                    .mt(dp(8.))
                    .max_h(dp(288.))
                    .overflow_y_scroll()
                    .text_sm()
                    .text_color(foreground.opacity(0.9))
                    .child(markdown::view(&parsed, &links, cx))
            });
            entries.push(
                div()
                    .px(dp(16.))
                    .py(dp(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(dp(12.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(whats_new),
                            )
                            .children(link),
                    )
                    .children(notes)
                    .into_any_element(),
            );
        }
        if let Some(automatic) = automatic.filter(|_| manages) {
            let control = switch(
                "auto-update",
                automatic_label.clone(),
                automatic.unwrap_or(false),
                automatic.is_none() || self.about.saving,
                |this, on, cx| this.set_automatic(on, cx),
                cx,
            );
            entries.push(row(
                automatic_label,
                Some(automatic_hint),
                Some(control),
                cx,
            ));
        }
        entries
    }

    pub(super) fn about_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ask_to_stop_work(window, cx);
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let [title, version_label, machine_label, protocol_label] = [
            "settings.about",
            "settings.version",
            "settings.host",
            "settings.protocol",
        ]
        .map(t);
        let device = store.device.as_ref();
        let version = device.map(|d| d.version.clone()).unwrap_or_default();
        let machine = device
            .map(|d| format!("{} · {}", d.hostname, d.platform))
            .unwrap_or_default();
        let protocol = device
            .map(|d| format!("v{}", d.protocol_version))
            .unwrap_or_default();
        let version = value(version, cx);
        let mut entries = vec![row(version_label, None, version, cx)];
        entries.extend(self.update_rows(cx));
        let machine = value(machine, cx);
        entries.push(row(machine_label, None, machine, cx));
        let protocol = value(protocol, cx);
        entries.push(row(protocol_label, None, protocol, cx));
        div()
            .flex()
            .flex_col()
            .child(section_title(title, None))
            .child(group(entries, cx))
            .into_any_element()
    }
}

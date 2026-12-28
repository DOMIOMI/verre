//! About: the version and machine, and the updates of this computer and of a shown host.

use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::*;
use verre_client::{
    markdown::Files,
    store::Machine,
    updates::{self, Status},
};

use super::{
    SettingsView,
    parts::{group, row, section_title, switch},
};
use crate::{
    theme,
    ui::{
        dialogs, hosts, markdown,
        markdown::{Links, MarkdownCache, Source},
        rows, widgets,
        widgets::dp,
    },
};

#[derive(Default)]
pub(super) struct State {
    /// The active-work question is on screen.
    asking: bool,
    enable_beta: Option<Machine>,
    /// The machine whose automatic update switch is being saved.
    saving: Option<Machine>,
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
    fn set_automatic(&mut self, machine: Machine, on: bool, cx: &mut Context<Self>) {
        self.about.saving = Some(machine);
        cx.notify();
        let (sender, saved) = tokio::sync::oneshot::channel();
        self.act(cx, |store| {
            store.set_auto_update(machine, on, move |_| {
                let _ = sender.send(());
            })
        });
        cx.spawn(async move |this, cx| {
            let _ = saved.await;
            let _ = this.update(cx, |this, cx| {
                this.about.saving = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_for_beta(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(machine) = self.about.enable_beta.take() else {
            return;
        };
        let store = &self.model.read(cx).store;
        let title = store.tr("update.betaTitle").to_owned();
        let body = store.tr("update.betaBody").to_owned();
        let (cancel, confirm) = (store.tr("common.cancel"), store.tr("update.betaConfirm"));
        let model = self.model.clone();
        window.defer(cx, move |window, cx| {
            dialogs::confirm(
                title,
                body,
                cancel,
                confirm,
                false,
                window,
                cx,
                move |_, cx| {
                    model.update(cx, |model, cx| {
                        model.act(cx, |store| store.set_beta_updates(machine, true))
                    });
                },
            );
        });
    }

    /// Asks before an update stops running work.
    fn ask_to_stop_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = &self.model.read(cx).store;
        let confirming = [Machine::Device, Machine::Host]
            .into_iter()
            .find(|machine| store.updates_of(*machine).confirm);
        let Some(machine) = confirming.filter(|_| !self.about.asking) else {
            return;
        };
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
                        model.act(cx, |store| store.install_update(machine, true))
                    });
                },
                move |cx| {
                    closing.update(cx, |model, cx| {
                        model.act(cx, |store| store.dismiss_update_confirm(machine))
                    });
                    let _ = view.update(cx, |this, _| this.about.asking = false);
                },
            );
        });
    }

    fn update_rows(&mut self, machine: Machine, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let info = store.machine_info(machine);
        let state = store.updates_of(machine);
        let (suffix, notes_key) = match machine {
            Machine::Device => (0usize, "release-notes"),
            Machine::Host => (1usize, "host-release-notes"),
        };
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
        let beta = store.beta_updates(machine);
        let beta_label = t("update.beta");
        let beta_hint = t("update.betaHint");
        let automatic = info
            .is_some_and(|info| info.self_update)
            .then(|| store.auto_update(machine));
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

        let check_button =
            Button::new(("update-check", suffix))
                .outline()
                .small()
                .icon(widgets::lucide("refresh-cw"))
                .label(if checking { checking_label } else { check })
                .loading(checking)
                .disabled(checking || installing)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.act(cx, |store| store.check_update(machine))
                }));
        let install_button = installable.then(|| {
            Button::new(("update-install", suffix))
                .primary()
                .small()
                .icon(widgets::lucide("download"))
                .label(if auto { install } else { page })
                .loading(installing)
                .disabled(installing)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.act(cx, |store| store.install_update(machine, false))
                }))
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
                    .id(("view-release", suffix))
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
                let parsed = self.about.notes.parsed(notes_key, &notes, source, cx);
                let links = Links {
                    model: self.model.clone(),
                    cwd: None,
                };
                div()
                    .id(("release-notes", suffix))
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
            let id = match machine {
                Machine::Device => "auto-update",
                Machine::Host => "host-auto-update",
            };
            let control = switch(
                id,
                automatic_label.clone(),
                automatic.unwrap_or(false),
                automatic.is_none() || self.about.saving == Some(machine),
                move |this, on, cx| this.set_automatic(machine, on, cx),
                cx,
            );
            entries.push(row(
                automatic_label,
                Some(automatic_hint),
                Some(control),
                cx,
            ));
        }
        if let Some(beta) = beta.filter(|_| manages && automatic.is_some()) {
            let id = match machine {
                Machine::Device => "beta-updates",
                Machine::Host => "host-beta-updates",
            };
            let control = switch(
                id,
                beta_label.clone(),
                beta,
                checking || installing || self.about.saving == Some(machine),
                move |this, on, cx| {
                    if on {
                        this.about.enable_beta = Some(machine);
                        cx.notify();
                    } else {
                        this.act(cx, |store| store.set_beta_updates(machine, false));
                    }
                },
                cx,
            );
            entries.push(row(beta_label, Some(beta_hint), Some(control), cx));
        }
        entries
    }

    pub(super) fn about_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ask_to_stop_work(window, cx);
        self.ask_for_beta(window, cx);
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
        entries.extend(self.update_rows(Machine::Device, cx));
        let machine = value(machine, cx);
        entries.push(row(machine_label, None, machine, cx));
        let protocol = value(protocol, cx);
        entries.push(row(protocol_label, None, protocol, cx));
        let store = &self.model.read(cx).store;
        let shown = store
            .app
            .as_ref()
            .filter(|_| store.shown_host_name().is_some());
        let host = shown.map(|app| {
            let about = format!("{} · {} · {}", app.version, app.hostname, app.platform);
            let label = store.tr("settings.version");
            (hosts::row_label(label, store, cx), about)
        });
        let host = host.map(|(label, about)| {
            let about = value(about, cx);
            let mut entries = vec![row(label, None, about, cx)];
            entries.extend(self.update_rows(Machine::Host, cx));
            group(entries, cx).mt(dp(16.))
        });
        div()
            .flex()
            .flex_col()
            .child(section_title(title, None))
            .child(group(entries, cx))
            .children(host)
            .into_any_element()
    }
}

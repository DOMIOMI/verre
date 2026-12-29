//! Remote: how paired devices reach this computer, and the other hosts it controls. Ports the
//! Remote section of `SettingsView.tsx`. Everything here belongs to this computer's core.

use std::{collections::HashMap, time::Duration};

use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::Button,
    input::{Input, InputEvent, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qrcode::{Color, EcLevel, QrCode};
use serde_json::{Value, json};
use verre_client::{
    RequestError,
    format::host_origin,
    store::{Status, Store},
};
use verre_proto::rpc::{
    HostCheck, HostRemoveResult, HostState, LanInterface, Pairing, RemoteDevice, RemoteStatus,
    SavedHost,
};

use super::{
    SettingsView,
    parts::{Tone, badge, group, rich_row, row, section_title, select, switch},
};
use crate::{
    model::now_ms,
    theme,
    ui::{actions, dialogs, rows, sidebar::ago, widgets, widgets::dp},
};

/// The status is re-read on focus no more often than this.
const FOCUS_REFRESH_MS: i64 = 3_000;
const MAX_HOST_NAME: usize = 60;

/// A setup step: whether it is done, what it says, and a link with its label.
type Step = (bool, String, Option<(&'static str, &'static str)>);

struct Inputs {
    proxy: Entity<InputState>,
    address: Entity<InputState>,
    code: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

struct Rename {
    id: String,
    input: Entity<InputState>,
    _subscription: Subscription,
}

/// Why a saved host that is not connected does not answer.
struct Check {
    connected: bool,
    result: Option<HostCheck>,
}

#[derive(Default)]
pub(super) struct State {
    inputs: Option<Inputs>,
    error: Option<String>,
    /// Actions whose answer is still to come.
    busy: u32,
    /// Answers to anything but the latest status request are dropped.
    seq: u64,
    pairing: Option<Pairing>,
    show_manage: bool,
    lan_address: String,
    saving_resume: bool,
    adding: bool,
    rename: Option<Rename>,
    checks: HashMap<String, Check>,
    refreshed_at: i64,
    /// Redraws the countdown of a shown code.
    tick: Option<Task<()>>,
}

fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(theme::color(cx, "mutedForeground"))
        .child(text.into())
}

fn warning(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(theme::color(cx, "warningForeground"))
        .child(text.into())
}

fn mono(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .min_w_0()
        .font_family(rows::mono(cx))
        .text_xs()
        .child(text.into())
}

fn small(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).outline().small().label(label.into())
}

fn qr_code(value: &str) -> Option<AnyElement> {
    const SIZE: f32 = 148.;
    const MARGIN: usize = 4;
    let code = QrCode::with_error_correction_level(value, EcLevel::M).ok()?;
    let width = code.width();
    let modules = code.to_colors();
    Some(
        div()
            .flex_none()
            .size(dp(SIZE))
            .rounded(dp(8.))
            .overflow_hidden()
            .bg(white())
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let unit = bounds.size.width / (width + MARGIN * 2) as f32;
                        for (index, _) in modules
                            .iter()
                            .enumerate()
                            .filter(|(_, color)| **color == Color::Dark)
                        {
                            let (x, y) = (index % width + MARGIN, index / width + MARGIN);
                            let origin = bounds.origin + point(unit * x as f32, unit * y as f32);
                            // A hair over one module, so no seams show between neighbours.
                            let side = unit + px(0.3);
                            window.paint_quad(fill(Bounds::new(origin, size(side, side)), black()));
                        }
                    },
                )
                .size_full(),
            )
            .into_any_element(),
    )
}

impl SettingsView {
    pub(super) fn enter_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = |this: &Self, key: &str, cx: &App| this.model.read(cx).store.tr(key);
        let code_hint = t(self, "settings.hostCode", cx);
        let proxy =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://verre.example.com"));
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("https://host.example"));
        let code = cx.new(|cx| InputState::new(window, cx).placeholder(code_hint));
        let subscriptions = vec![
            cx.subscribe_in(&proxy, window, |this, _, event, _, cx| match event {
                InputEvent::PressEnter { .. } => this.start_proxy(cx),
                _ => cx.notify(),
            }),
            cx.subscribe_in(&address, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.add_host(window, cx),
                _ => cx.notify(),
            }),
            cx.subscribe_in(&code, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.add_host(window, cx),
                _ => cx.notify(),
            }),
        ];
        self.remote.inputs = Some(Inputs {
            proxy,
            address,
            code,
            _subscriptions: subscriptions,
        });
        self.refresh_remote(cx);
    }

    /// Re-reads the status when the user comes back, while there is no address to show: that is
    /// when they may have just installed or started Tailscale.
    pub(super) fn focus_remote(&mut self, cx: &mut Context<Self>) {
        let store = &self.model.read(cx).store;
        let waiting = store
            .remote
            .as_ref()
            .is_some_and(|r| address_of(r).is_none());
        if waiting
            && self.remote.busy == 0
            && now_ms() - self.remote.refreshed_at >= FOCUS_REFRESH_MS
        {
            self.refresh_remote(cx);
        }
    }

    /// Sends a request that answers with the remote status; only the latest answer is taken.
    fn remote_status(&mut self, method: &'static str, params: Value, cx: &mut Context<Self>) {
        self.remote.seq += 1;
        let seq = self.remote.seq;
        self.remote.error = None;
        self.remote.busy += 1;
        let answer = self.model.update(cx, |model, cx| {
            model.ask::<RemoteStatus>(cx, method, params)
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.remote.busy = this.remote.busy.saturating_sub(1);
                cx.notify();
                if seq != this.remote.seq {
                    return;
                }
                match answer {
                    Ok(Ok(status)) => {
                        if !status.enabled {
                            this.remote.pairing = None;
                        }
                        this.set_remote(status, cx);
                    }
                    Ok(Err(error)) => this.remote.error = Some(error.message),
                    Err(_) => {}
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn set_remote(&mut self, status: RemoteStatus, cx: &mut Context<Self>) {
        self.model.update(cx, |model, cx| {
            model.store.remote = Some(status);
            cx.notify();
        });
    }

    fn refresh_remote(&mut self, cx: &mut Context<Self>) {
        self.remote.refreshed_at = now_ms();
        self.remote_status("remote.status", json!({}), cx);
    }

    fn set_access(&mut self, params: Value, cx: &mut Context<Self>) {
        self.remote_status("remote.set", params, cx);
    }

    fn stop_access(&mut self, cx: &mut Context<Self>) {
        self.set_access(
            json!({"enabled": false, "tailscaleServe": false, "lan": false}),
            cx,
        );
    }

    fn start_proxy(&mut self, cx: &mut Context<Self>) {
        let Some(inputs) = &self.remote.inputs else {
            return;
        };
        let url = inputs.proxy.read(cx).value().trim().to_owned();
        if url.is_empty() || self.remote.busy > 0 {
            return;
        }
        self.set_access(
            json!({"enabled": true, "tailscaleServe": false, "lan": false, "externalUrl": url}),
            cx,
        );
    }

    /// Sends a request and hands its answer back on this view.
    fn then<T: serde::de::DeserializeOwned + 'static>(
        &mut self,
        method: &'static str,
        params: Value,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<T, RequestError>, &mut Context<Self>) + 'static,
    ) {
        let answer = self
            .model
            .update(cx, |model, cx| model.ask::<T>(cx, method, params));
        cx.spawn(async move |this, cx| {
            let Ok(answer) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                then(this, answer, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn error_toast(&mut self, error: RequestError, cx: &mut Context<Self>) {
        self.act(cx, |store| store.toast_error(error.message));
    }

    fn create_pairing(&mut self, manage: bool, cx: &mut Context<Self>) {
        self.remote.error = None;
        self.remote.busy += 1;
        let params = json!({ "manageHost": manage });
        self.then::<Pairing>("remote.createPairing", params, cx, |this, answer, cx| {
            this.remote.busy = this.remote.busy.saturating_sub(1);
            match answer {
                Ok(pairing) => {
                    let expires = pairing.expires_at;
                    this.model.update(cx, |model, _| {
                        if let Some(remote) = &mut model.store.remote {
                            remote.pairing_expires_at = Some(expires);
                        }
                    });
                    this.remote.pairing = Some(pairing);
                }
                Err(error) => this.remote.error = Some(error.message),
            }
        });
    }

    fn save_resume(&mut self, on: bool, cx: &mut Context<Self>) {
        self.remote.saving_resume = true;
        let (sender, saved) = tokio::sync::oneshot::channel();
        self.act(cx, |store| {
            store.update_settings(json!({ "remoteResume": on }), move |_, _| {
                let _ = sender.send(());
            })
        });
        cx.spawn(async move |this, cx| {
            let _ = saved.await;
            let _ = this.update(cx, |this, cx| {
                this.remote.saving_resume = false;
                this.refresh_remote(cx);
            });
        })
        .detach();
    }

    fn add_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(inputs) = &self.remote.inputs else {
            return;
        };
        let (address, code) = (inputs.address.clone(), inputs.code.clone());
        let typed = address.read(cx).value().to_string();
        let pairing = code.read(cx).value().trim().to_owned();
        if self.remote.adding || typed.trim().is_empty() || pairing.is_empty() {
            return;
        }
        let Some(origin) = host_origin(&typed) else {
            self.act(cx, |store| {
                store.toast_error(store.tr("settings.hostInvalid"))
            });
            return;
        };
        self.remote.adding = true;
        let params = json!({"address": origin, "code": pairing});
        let answer = self.model.update(cx, |model, cx| {
            model.ask::<SavedHost>(cx, "hosts.add", params)
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(answer) = answer.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                this.remote.adding = false;
                cx.notify();
                match answer {
                    Ok(host) => {
                        for input in [&address, &code] {
                            input.update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        this.remove_recent(&origin, cx);
                        this.act(cx, |store| {
                            let text = store.trv("settings.hostAdded", &[("host", &host.name)]);
                            store.toast_success(text);
                        });
                    }
                    Err(error) => this.error_toast(error, cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn remove_recent(&mut self, origin: &str, cx: &mut Context<Self>) {
        let recent = recent_hosts(&self.model.read(cx).store);
        if recent.iter().any(|host| host == origin) {
            let kept: Vec<_> = recent.into_iter().filter(|host| host != origin).collect();
            self.act(cx, |store| {
                store.save_pref("recentHosts", json!(kept), true)
            });
        }
    }

    /// Puts an address into the form and moves the caret to its code.
    fn enter_code(&mut self, address: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(inputs) = &self.remote.inputs else {
            return;
        };
        let address = address.to_owned();
        inputs
            .address
            .update(cx, |input, cx| input.set_value(address, window, cx));
        inputs.code.read(cx).focus_handle(cx).focus(window, cx);
    }

    fn start_rename(&mut self, host: &SavedHost, window: &mut Window, cx: &mut Context<Self>) {
        let name = host.name.clone();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                this.finish_rename(true, cx);
            }
        });
        input.read(cx).focus_handle(cx).focus(window, cx);
        self.remote.rename = Some(Rename {
            id: host.id.clone(),
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn finish_rename(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some(rename) = self.remote.rename.take() else {
            return;
        };
        cx.notify();
        let name: String = rename
            .input
            .read(cx)
            .value()
            .trim()
            .chars()
            .take(MAX_HOST_NAME)
            .collect();
        let unchanged = self.model.read(cx).store.host_name(&rename.id) == Some(name.as_str());
        if !save || name.is_empty() || unchanged {
            return;
        }
        let params = json!({"id": rename.id, "name": name});
        self.then::<SavedHost>("hosts.rename", params, cx, |this, answer, cx| {
            if let Err(error) = answer {
                this.error_toast(error, cx);
            }
        });
    }

    fn ask_remove(&mut self, host: &SavedHost, window: &mut Window, cx: &mut Context<Self>) {
        let store = &self.model.read(cx).store;
        let vars = [("host", host.name.as_str())];
        let title = store.trv("settings.hostRemoveTitle", &vars);
        let body = store.trv("settings.hostRemoveBody", &vars);
        let (cancel, remove) = (store.tr("common.cancel"), store.tr("settings.hostRemove"));
        let (view, host) = (cx.weak_entity(), host.clone());
        dialogs::confirm(
            title,
            body,
            cancel,
            remove,
            true,
            window,
            cx,
            move |_, cx| {
                let host = host.clone();
                let _ = view.update(cx, |this, cx| {
                    let params = json!({ "id": host.id });
                    this.then::<HostRemoveResult>(
                        "hosts.remove",
                        params,
                        cx,
                        move |this, answer, cx| match answer {
                            Ok(result) if !result.revoked => this.act(cx, |store| {
                                let vars = [("host", host.name.as_str())];
                                let text = store.trv("settings.hostNotRevoked", &vars);
                                store.toast_info(text);
                            }),
                            Ok(_) => {}
                            Err(error) => this.error_toast(error, cx),
                        },
                    );
                });
            },
        );
    }

    /// Asks about saved hosts whenever one stops being connected.
    fn check_hosts(&mut self, cx: &mut Context<Self>) {
        let store = &self.model.read(cx).store;
        let states: Vec<(String, bool)> = store
            .hosts
            .iter()
            .map(|host| {
                let open = store.host_connection(Some(&host.id)) == Status::Open;
                (host.id.clone(), open)
            })
            .collect();
        for (id, connected) in states {
            if self
                .remote
                .checks
                .get(&id)
                .is_some_and(|check| check.connected == connected)
            {
                continue;
            }
            let check = Check {
                connected,
                result: None,
            };
            self.remote.checks.insert(id.clone(), check);
            if connected {
                continue;
            }
            let params = json!({ "id": id });
            self.then::<HostCheck>("hosts.check", params, cx, move |this, answer, _| {
                if let Some(check) = this.remote.checks.get_mut(&id)
                    && !check.connected
                {
                    check.result = answer.ok();
                }
            });
        }
    }

    /// Redraws every second while a code counts down.
    fn count_down(&mut self, running: bool, cx: &mut Context<Self>) {
        if !running {
            self.remote.tick = None;
        } else if self.remote.tick.is_none() {
            self.remote.tick = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        }
    }

    pub(super) fn remote_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(remote) = self.model.read(cx).store.remote.clone() else {
            return match self.remote.error.clone() {
                Some(error) => {
                    let retry = self.model.read(cx).store.tr("common.retry");
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(dp(12.))
                        .child(warning(error, cx))
                        .child(
                            small("remote-retry", retry)
                                .on_click(cx.listener(|this, _, _, cx| this.refresh_remote(cx))),
                        )
                        .into_any_element()
                }
                None => div()
                    .py(dp(40.))
                    .flex()
                    .justify_center()
                    .child(widgets::spinner().color(theme::color(cx, "mutedForeground")))
                    .into_any_element(),
            };
        };
        self.check_hosts(cx);
        let expiry = self
            .remote
            .pairing
            .as_ref()
            .filter(|pairing| Some(pairing.expires_at) == remote.pairing_expires_at)
            .map(|pairing| pairing.expires_at);
        self.count_down(expiry.is_some_and(|at| at > now_ms()), cx);

        let mut page = div().flex().flex_col().gap(dp(24.));
        page = page.child(self.access(&remote, cx));
        if address_of(&remote).is_some() {
            page = page.child(self.pairing_codes(&remote, cx));
        }
        page = page.child(self.devices(&remote.devices, cx));
        page.child(self.other_hosts(cx)).into_any_element()
    }

    fn access(&mut self, remote: &RemoteStatus, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.remote.busy > 0;
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let address = address_of(remote);
        let resume = store.settings.as_ref().map(|s| s.remote_resume);
        let stop_label = t("settings.remoteStop");
        let start_label = t("settings.remoteStart");
        let target = format!("http://127.0.0.1:{}", remote.port);
        let proxy_target = store.trv("settings.remoteProxyTarget", &[("target", &target)]);
        let restore_error = remote
            .resume_error
            .as_ref()
            .map(|error| store.trv("settings.remoteRestoringError", &[("error", error)]));
        let title = t("settings.remote");
        let [
            active,
            lan_hint_active,
            stopped,
            restoring,
            restoring_hint,
            tailscale,
            enable_hint,
            missing,
            running,
            serve,
            refresh,
            lan,
            proxy,
            resume_label,
            resume_hint,
        ] = [
            "settings.remoteActive",
            "settings.lanActiveHint",
            "settings.tailscaleStopped",
            "settings.remoteRestoring",
            "settings.remoteRestoringHint",
            "settings.tailscale",
            "settings.remoteEnableHint",
            "settings.tailscaleMissing",
            "settings.tailscaleRunning",
            "settings.tailscaleServe",
            "settings.remoteRefresh",
            "settings.lan",
            "settings.remoteProxy",
            "settings.remoteResume",
            "settings.remoteResumeHint",
        ]
        .map(t);
        // The server runs on the computer Verre runs on, whose firewall asks.
        let windows = store
            .app
            .as_ref()
            .is_some_and(|app| app.platform == "windows");
        let firewall = if windows {
            store.tr("settings.lanFirewallWindows")
        } else {
            ""
        };
        let lan_hint = SharedString::from(store.trv("settings.lanHint", &[("firewall", firewall)]));
        let setup = (address.is_none() && !tailscale_ready(remote))
            .then(|| self.tailscale_setup(remote, cx));
        let stop = |id: &'static str, cx: &mut Context<Self>| {
            small(id, stop_label.clone())
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| this.stop_access(cx)))
                .into_any_element()
        };

        let mut entries = Vec::new();
        if remote.enabled {
            let hint = match &address {
                Some(address) => div()
                    .flex()
                    .flex_col()
                    .gap(dp(2.))
                    .child(mono(address.clone(), cx))
                    .when(remote.lan_url.is_some(), |d| {
                        d.child(warning(lan_hint_active, cx))
                    }),
                None => div().child(stopped.clone()),
            };
            let control = stop("remote-stop", cx);
            entries.push(rich_row(
                active,
                Some(hint.into_any_element()),
                Some(control),
                cx,
            ));
        }
        if remote.restoring {
            let hint = div()
                .flex()
                .flex_col()
                .gap(dp(2.))
                .child(restoring_hint)
                .children(restore_error.map(|error| warning(error, cx)))
                .into_any_element();
            let control = stop("remote-stop-restoring", cx);
            entries.push(rich_row(restoring, Some(hint), Some(control), cx));
        }
        if address.is_none() {
            let found = &remote.tailscale;
            let (tone, state) = if !found.installed {
                (Tone::Error, missing)
            } else if found.running {
                (Tone::Success, running)
            } else {
                (Tone::Warning, stopped)
            };
            let button = if found.running {
                small("tailscale-serve", serve).on_click(cx.listener(|this, _, _, cx| {
                    this.set_access(
                        json!({"enabled": true, "tailscaleServe": true, "lan": false}),
                        cx,
                    )
                }))
            } else {
                small("tailscale-refresh", refresh)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_remote(cx)))
            };
            let control = div()
                .flex()
                .items_center()
                .gap(dp(8.))
                .child(badge(tone, cx).child(state))
                .child(button.disabled(busy))
                .into_any_element();
            entries.push(row(tailscale, Some(enable_hint), Some(control), cx));
        }
        entries.extend(setup);
        if address.is_none() {
            let selected = selected_lan(&remote.lan_interfaces, &self.remote.lan_address);
            let choice = selected
                .filter(|_| remote.lan_interfaces.len() > 1)
                .map(|lan| {
                    let options = remote
                        .lan_interfaces
                        .iter()
                        .map(|i| {
                            let label = format!("{} · {}", i.name, i.address);
                            (i.address.clone(), SharedString::from(label))
                        })
                        .collect();
                    let current = format!("{} · {}", lan.name, lan.address);
                    select(
                        "lan-interface",
                        current,
                        options,
                        lan.address.clone(),
                        busy,
                        |this, value, _, cx| {
                            this.remote.lan_address = value.to_owned();
                            cx.notify();
                        },
                        cx,
                    )
                });
            let chosen = selected.map(|lan| lan.address.clone());
            let start = small("lan-start", start_label.clone())
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut params = json!({"enabled": true, "tailscaleServe": false, "lan": true});
                    if let Some(address) = &chosen {
                        params["lanAddress"] = address.clone().into();
                    }
                    this.set_access(params, cx);
                }));
            let control = div()
                .flex()
                .flex_wrap()
                .justify_end()
                .items_center()
                .gap(dp(8.))
                .children(choice)
                .child(start)
                .into_any_element();
            entries.push(row(lan, Some(lan_hint), Some(control), cx));
            if let Some(inputs) = &self.remote.inputs {
                let empty = inputs.proxy.read(cx).value().trim().is_empty();
                entries.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(dp(12.))
                        .px(dp(16.))
                        .py(dp(12.))
                        .child(
                            div()
                                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(proxy))
                                .child(muted(proxy_target, cx).mt(dp(2.))),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(dp(8.))
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Input::new(&inputs.proxy)
                                            .accessibility_id("proxy-url")
                                            .disabled(busy),
                                    ),
                                )
                                .child(
                                    small("proxy-start", start_label.clone())
                                        .disabled(busy || empty)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.start_proxy(cx)),
                                        ),
                                ),
                        )
                        .into_any_element(),
                );
            }
        }
        let resume_switch = switch(
            "remote-resume",
            resume_label.clone(),
            resume.unwrap_or(false),
            resume.is_none() || self.remote.saving_resume,
            |this, on, cx| this.save_resume(on, cx),
            cx,
        );
        let resume_row = row(resume_label, Some(resume_hint), Some(resume_switch), cx);
        let error = self.remote.error.clone().map(|error| {
            div()
                .mb(dp(12.))
                .px(dp(12.))
                .py(dp(8.))
                .rounded(dp(8.))
                .border_1()
                .border_color(theme::color(cx, "destructive").opacity(0.3))
                .text_sm()
                .text_color(theme::color(cx, "errorForeground"))
                .child(error)
        });
        div()
            .child(section_title(title, None))
            .children(error)
            .child(group(entries, cx))
            .child(group(vec![resume_row], cx).mt(dp(16.)))
            .into_any_element()
    }

    /// The first-run checklist; Verre can see whether the first two steps are done.
    fn tailscale_setup(&self, remote: &RemoteStatus, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let found = &remote.tailscale;
        let step = store.trv(
            "settings.tailscaleStepServe",
            &[
                ("serve", store.tr("settings.tailscaleServe")),
                ("pair", store.tr("settings.pairDevice")),
            ],
        );
        let steps: [Step; 3] = [
            (
                found.installed && found.running,
                store.tr("settings.tailscaleStepInstall").into(),
                Some((
                    "https://tailscale.com/download",
                    store.tr("settings.tailscaleDownload"),
                )),
            ),
            (
                found.https_ready,
                store.tr("settings.tailscaleStepHttps").into(),
                Some((
                    "https://login.tailscale.com/admin/dns",
                    store.tr("settings.tailscaleDnsSettings"),
                )),
            ),
            (false, step, None),
        ];
        let hint =
            (found.running && !found.https_ready).then(|| store.tr("settings.tailscaleIpHint"));
        let foreground = theme::color(cx, "foreground");
        let success = theme::color(cx, "success");
        let border = theme::color(cx, "border");
        let list = steps
            .into_iter()
            .enumerate()
            .map(|(index, (done, text, link))| {
                let mark = if done {
                    widgets::icon("circle-check", 14., success).into_any_element()
                } else {
                    div()
                        .size(dp(14.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .border_1()
                        .border_color(border)
                        .text_size(rems(9. / 16.))
                        .child((index + 1).to_string())
                        .into_any_element()
                };
                let link = link.map(|(href, label)| {
                    div()
                        .id(("tailscale-link", index))
                        .flex()
                        .items_center()
                        .gap(dp(4.))
                        .text_color(foreground)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .child(SharedString::from(label.to_owned()))
                        .child(widgets::icon("external-link", 12., foreground))
                        .on_click(move |_, _, cx| cx.open_url(href))
                });
                div().flex().items_start().gap(dp(8.)).child(mark).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap(dp(4.))
                        .child(text)
                        .children(link),
                )
            });
        div()
            .flex()
            .flex_col()
            .gap(dp(8.))
            .px(dp(16.))
            .py(dp(12.))
            .text_xs()
            .text_color(theme::color(cx, "mutedForeground"))
            .children(list)
            .children(hint.map(|hint| div().child(hint)))
            .into_any_element()
    }

    fn pairing_codes(&mut self, remote: &RemoteStatus, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.remote.busy > 0;
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let secure = address_of(remote).is_some_and(|address| address.starts_with("https://"));
        let shown = self
            .remote
            .pairing
            .clone()
            .filter(|pairing| Some(pairing.expires_at) == remote.pairing_expires_at);
        let left = shown
            .as_ref()
            .map_or(0, |pairing| pairing.expires_at - now_ms());
        let hint = store.trv("settings.pairHint", &[("time", &countdown(left))]);
        let [
            title,
            pair,
            new_code,
            manage,
            copy_link,
            expired,
            mobile,
            warning_text,
            manage_code,
        ] = [
            "settings.pairDevice",
            "settings.pairDevice",
            "settings.newCode",
            "settings.manageHost",
            "settings.remoteCopyLink",
            "settings.pairExpired",
            "settings.mobileHint",
            "settings.manageWarning",
            "settings.manageCode",
        ]
        .map(t);
        let action = small("pair-device", if shown.is_some() { new_code } else { pair })
            .icon(widgets::lucide("smartphone"))
            .disabled(busy)
            .on_click(cx.listener(|this, _, _, cx| this.create_pairing(false, cx)))
            .into_any_element();
        let mut section = div().child(section_title(title, Some(action)));
        match shown {
            Some(pairing) => {
                let body = if left > 0 {
                    let link = pairing.url.clone().map(|url| {
                        let model = self.model.clone();
                        small("copy-pairing-link", copy_link).on_click(move |_, _, cx| {
                            actions::copy(&model, &url, cx);
                        })
                    });
                    div()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap(dp(20.))
                        .px(dp(16.))
                        .py(dp(20.))
                        .children(pairing.url.as_deref().and_then(qr_code))
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .items_start()
                                .gap(dp(8.))
                                .when(pairing.manage_host, |d| {
                                    d.child(badge(Tone::Warning, cx).child(manage.clone()))
                                })
                                .child(
                                    div()
                                        .font_family(rows::mono(cx))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .map(|d| {
                                            if pairing.manage_host {
                                                d.text_xl()
                                            } else {
                                                d.text_3xl()
                                            }
                                        })
                                        .child(pairing.code.clone()),
                                )
                                .child(muted(hint, cx))
                                .children(link),
                        )
                        .into_any_element()
                } else {
                    div()
                        .px(dp(16.))
                        .py(dp(20.))
                        .text_sm()
                        .text_color(theme::color(cx, "mutedForeground"))
                        .child(expired)
                        .into_any_element()
                };
                let mut entries = vec![body];
                if secure {
                    entries.push(muted(mobile, cx).px(dp(16.)).py(dp(10.)).into_any_element());
                }
                section = section.child(group(entries, cx));
            }
            None if secure => section = section.child(muted(mobile, cx)),
            None => {}
        }
        if secure {
            let open = self.remote.show_manage;
            let quiet = theme::color(cx, "mutedForeground");
            let disclosure = div()
                .id("manage-disclosure")
                .mt(dp(12.))
                .py(dp(4.))
                .flex()
                .items_center()
                .gap(dp(8.))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(quiet)
                .cursor_pointer()
                .child(widgets::icon(
                    if open {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    14.,
                    quiet,
                ))
                .child(manage)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.remote.show_manage = !this.remote.show_manage;
                    cx.notify();
                }));
            section = section.child(disclosure);
            if open {
                let code = small("manage-code", manage_code)
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.create_pairing(true, cx)));
                let entry = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(dp(12.))
                    .px(dp(16.))
                    .py(dp(12.))
                    .child(warning(warning_text, cx).flex_1().min_w_0())
                    .child(code)
                    .into_any_element();
                section = section.child(group(vec![entry], cx).mt(dp(8.)));
            }
        }
        section.into_any_element()
    }

    fn devices(&mut self, devices: &[RemoteDevice], cx: &mut Context<Self>) -> AnyElement {
        let model = self.model.read(cx);
        let store = &model.store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let [title, none, manage, current, never, revoke] = [
            "settings.devices",
            "settings.noDevices",
            "settings.manageHost",
            "settings.thisDevice",
            "settings.neverSeen",
            "settings.revoke",
        ]
        .map(t);
        let seen: Vec<SharedString> = devices
            .iter()
            .map(|device| match device.last_seen_at {
                Some(at) => store
                    .trv("settings.lastSeen", &[("time", &ago(model, at))])
                    .into(),
                None => never.clone(),
            })
            .collect();
        let foreground = theme::color(cx, "mutedForeground");
        let mut entries = Vec::new();
        if devices.is_empty() {
            let label = div().text_color(foreground).child(none);
            entries.push(row(label, None, None, cx));
        }
        for (device, seen) in devices.iter().zip(seen) {
            let label = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(dp(8.))
                .child(widgets::icon("smartphone", 16., foreground))
                .child(device.name.clone())
                .when(device.manage_host, |d| {
                    d.child(badge(Tone::Warning, cx).child(manage.clone()))
                })
                .when(device.current, |d| {
                    d.child(badge(Tone::Info, cx).child(current.clone()))
                });
            let id = device.id.clone();
            let button = Button::new(SharedString::from(format!("revoke-{id}")))
                .outline()
                .xsmall()
                .label(revoke.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let params = json!({ "deviceId": id });
                    this.then::<RemoteStatus>(
                        "remote.revokeDevice",
                        params,
                        cx,
                        |this, answer, cx| match answer {
                            Ok(status) => this.set_remote(status, cx),
                            Err(error) => this.error_toast(error, cx),
                        },
                    );
                }))
                .into_any_element();
            entries.push(row(label, Some(seen), Some(button), cx));
        }
        div()
            .child(section_title(title, None))
            .child(group(entries, cx))
            .into_any_element()
    }

    fn other_hosts(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let hosts = self.model.read(cx).store.hosts.clone();
        let mut entries: Vec<AnyElement> =
            hosts.iter().map(|host| self.saved_host(host, cx)).collect();
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let [title, hint, connect, remove] = [
            "settings.otherHosts",
            "settings.hostHint",
            "settings.connectHost",
            "settings.hostRemove",
        ]
        .map(t);
        let earlier: Vec<String> = recent_hosts(store)
            .into_iter()
            .filter(|origin| !hosts.iter().any(|host| host.address == *origin))
            .collect();
        let adding = self.remote.adding;
        if let Some(inputs) = &self.remote.inputs {
            let blank = inputs.address.read(cx).value().trim().is_empty()
                || inputs.code.read(cx).value().trim().is_empty();
            entries.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(dp(12.))
                    .px(dp(16.))
                    .py(dp(12.))
                    .child(muted(hint, cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(dp(8.))
                            .child(
                                div().flex_grow(3.).flex_basis(px(0.)).min_w_0().child(
                                    Input::new(&inputs.address)
                                        .accessibility_id("host-address")
                                        .disabled(adding),
                                ),
                            )
                            .child(
                                div().flex_grow(2.).flex_basis(px(0.)).min_w_0().child(
                                    Input::new(&inputs.code)
                                        .accessibility_id("host-code")
                                        .disabled(adding),
                                ),
                            )
                            .child(
                                small("host-add", connect.clone())
                                    .loading(adding)
                                    .disabled(blank || adding)
                                    .on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.add_host(window, cx)
                                        }),
                                    ),
                            ),
                    )
                    .into_any_element(),
            );
        }
        for (index, origin) in earlier.into_iter().enumerate() {
            let (pair, forget) = (origin.clone(), origin.clone());
            let control = div()
                .flex()
                .items_center()
                .gap(dp(8.))
                .child(
                    small(("recent-connect", index), connect.clone())
                        .xsmall()
                        .disabled(adding)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.enter_code(&pair, window, cx)
                        })),
                )
                .child(
                    widgets::icon_button_xs(("recent-remove", index), "x", remove.clone(), cx)
                        .disabled(adding)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.remove_recent(&forget, cx)),
                        ),
                )
                .into_any_element();
            entries.push(row(mono(origin, cx), None, Some(control), cx));
        }
        div()
            .child(section_title(title, None))
            .child(group(entries, cx))
            .into_any_element()
    }

    fn saved_host(&mut self, host: &SavedHost, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let shown = store.host.as_deref() == Some(host.id.as_str());
        let connected = store.host_connection(Some(&host.id)) == Status::Open;
        let check = self
            .remote
            .checks
            .get(&host.id)
            .and_then(|check| check.result.as_ref());
        let state = if connected {
            Some(HostState::Ready)
        } else {
            check.map(|check| check.state)
        };
        let message = check
            .filter(|check| check.state == HostState::Offline && !connected)
            .and_then(|check| check.message.clone());
        let status = state.map(|state| match state {
            HostState::Ready => (Tone::Success, t("host.online")),
            HostState::Offline => (Tone::Outline, t("host.offline")),
            HostState::Unpaired => (Tone::Warning, t("host.unpaired")),
            HostState::Incompatible => (Tone::Warning, t("host.incompatible")),
        });
        let [pair_label, open_label, rename_label, remove_label] = [
            "settings.hostCode",
            "settings.hostOpen",
            "thread.rename",
            "settings.hostRemove",
        ]
        .map(t);
        let muted_color = theme::color(cx, "mutedForeground");
        let id = host.id.clone();
        let renaming = self
            .remote
            .rename
            .as_ref()
            .filter(|rename| rename.id == host.id)
            .map(|rename| rename.input.clone());
        let label = match renaming {
            Some(input) => div()
                .w_full()
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        this.finish_rename(false, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(Input::new(&input).accessibility_id("host-name")),
            None => div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(dp(8.))
                .child(widgets::icon("server", 16., muted_color))
                .child(div().min_w_0().truncate().child(host.name.clone()))
                .child(match status {
                    Some((tone, text)) => badge(tone, cx).child(text).into_any_element(),
                    None => widgets::spinner()
                        .small()
                        .color(muted_color)
                        .into_any_element(),
                }),
        };
        let hint = div()
            .flex()
            .flex_col()
            .gap(dp(2.))
            .child(mono(host.address.clone(), cx))
            .children(message.map(|message| div().child(message)))
            .into_any_element();
        let mut control = div().flex().items_center().gap(dp(8.));
        if state == Some(HostState::Unpaired) {
            let address = host.address.clone();
            control = control.child(
                small(SharedString::from(format!("pair-{id}")), pair_label)
                    .xsmall()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.enter_code(&address, window, cx)
                    })),
            );
        } else if !shown {
            let id = id.clone();
            control = control.child(
                small(SharedString::from(format!("open-{id}")), open_label)
                    .xsmall()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = id.clone();
                        this.act(cx, |store| store.switch_host(Some(id), None))
                    })),
            );
        }
        let (renamed, removed) = (host.clone(), host.clone());
        control = control
            .child(
                widgets::icon_button_xs(
                    SharedString::from(format!("rename-{id}")),
                    "pencil",
                    rename_label,
                    cx,
                )
                .on_click(
                    cx.listener(move |this, _, window, cx| this.start_rename(&renamed, window, cx)),
                ),
            )
            .child(
                widgets::icon_button_xs(
                    SharedString::from(format!("remove-{id}")),
                    "x",
                    remove_label,
                    cx,
                )
                .on_click(
                    cx.listener(move |this, _, window, cx| this.ask_remove(&removed, window, cx)),
                ),
            );
        rich_row(label, Some(hint), Some(control.into_any_element()), cx)
    }
}

fn address_of(remote: &RemoteStatus) -> Option<String> {
    remote
        .external_url
        .clone()
        .or_else(|| remote.tailscale.serve_url.clone())
        .or_else(|| remote.lan_url.clone())
}

fn tailscale_ready(remote: &RemoteStatus) -> bool {
    let found = &remote.tailscale;
    found.installed && found.running && found.https_ready
}

fn selected_lan<'a>(interfaces: &'a [LanInterface], chosen: &str) -> Option<&'a LanInterface> {
    interfaces
        .iter()
        .find(|lan| lan.address == chosen)
        .or_else(|| interfaces.first())
}

/// `m:ss` left on a pairing code.
fn countdown(ms: i64) -> String {
    let seconds = (ms.max(0) + 500) / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// The addresses of earlier versions' connections, offered until paired or removed.
fn recent_hosts(store: &Store) -> Vec<String> {
    let listed = store.prefs.get("recentHosts").and_then(Value::as_array);
    listed
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|origin| host_origin(origin).as_deref() == Some(*origin))
        .take(8)
        .map(str::to_owned)
        .collect()
}

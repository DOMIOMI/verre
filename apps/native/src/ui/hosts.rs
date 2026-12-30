//! Which machine the window shows: the switcher, the tag beside what happens on another one, and
//! the screen for a host that will not let this computer in. Ports `components/HostSwitcher.tsx`.

use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use verre_client::store::{Route, SettingsSection, Status, Store};
use verre_proto::rpc::{HostState, SavedHost};

use super::{
    widgets,
    widgets::{RowTitle, dp},
};
use crate::{model::Model, theme};

/// Whether this window can show more than one machine. Nothing about hosts appears before that.
pub fn has_hosts(store: &Store) -> bool {
    !store.hosts.is_empty() || store.host.is_some()
}

/// Names the other machine next to what happens there; nothing on this computer.
pub fn tag(store: &Store, cx: &App) -> Option<AnyElement> {
    let name = SharedString::from(store.shown_host_name()?.to_owned());
    let tint = theme::color(cx, "info").opacity(if theme::is_dark(cx) { 0.16 } else { 0.1 });
    let color = theme::color(cx, "infoForeground");
    Some(
        widgets::with_tooltip(
            div()
                .id("host-tag")
                .h(dp(24.))
                .min_w_0()
                .max_w(dp(160.))
                .flex()
                .items_center()
                .gap(dp(4.))
                .px(dp(6.))
                .rounded(dp(6.))
                .bg(tint)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(widgets::icon("server", 12., color))
                .child(div().truncate().child(name.clone())),
            name,
        )
        .into_any_element(),
    )
}

/// A settings row's label, marked when what it changes belongs to the shown host.
pub fn row_label(label: impl Into<SharedString>, store: &Store, cx: &App) -> Tagged {
    let name = label.into();
    let element = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(dp(8.))
        .child(name.clone())
        .children(tag(store, cx));
    Tagged { name, element }
}

/// A row title that carries the host tag and still names its row.
pub struct Tagged {
    name: SharedString,
    element: Div,
}

impl IntoElement for Tagged {
    type Element = Div;

    fn into_element(self) -> Div {
        self.element
    }
}

impl RowTitle for Tagged {
    fn name(&self) -> Option<SharedString> {
        Some(self.name.clone())
    }
}

/// What one menu entry says about its machine.
struct Entry {
    id: Option<String>,
    name: SharedString,
    offline: bool,
    awaiting: u32,
    unread: u32,
}

/// Names the machine whose threads are shown, and changes it.
pub fn switcher(model: &Entity<Model>, cx: &App) -> Option<AnyElement> {
    let store = &model.read(cx).store;
    if !has_hosts(store) {
        return None;
    }
    let this_computer = SharedString::from(store.tr("host.thisComputer"));
    let current: SharedString = match &store.host {
        None => this_computer.clone(),
        Some(_) => store.shown_host_name().unwrap_or("…").to_owned().into(),
    };
    let entry = |id: Option<&str>, name: SharedString| {
        let shown = id == store.host.as_deref();
        let (awaiting, unread) = if shown {
            (0, 0)
        } else {
            store.host_activity(id.unwrap_or_default())
        };
        Entry {
            offline: !shown && id.is_some() && store.host_connection(id) == Status::Closed,
            id: id.map(str::to_owned),
            name,
            awaiting,
            unread,
        }
    };
    let mut entries = vec![entry(None, this_computer)];
    entries.extend(
        store
            .hosts
            .iter()
            .map(|host| entry(Some(&host.id), host.name.clone().into())),
    );
    let shown = store.host.clone();
    let (waiting, urgent) = store.waiting_elsewhere();
    let offline = SharedString::from(store.tr("host.offline"));
    let manage = SharedString::from(store.tr("host.manage"));
    let label = SharedString::from(format!("{}: {current}", store.tr("host.switch")));
    let muted = theme::color(cx, "mutedForeground");
    let dot = theme::color(cx, if urgent { "warning" } else { "info" });
    let model = model.clone();
    let button = Button::new("host-switch")
        .on_click(|_, _, _| {})
        .ghost()
        .small()
        // The kit's buttons keep their full width, which a long name would push over the rest.
        .min_w_0()
        .max_w_full()
        .flex_shrink(1.)
        .accessibility_label(label)
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(dp(6.))
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child(div().min_w_0().truncate().child(current))
                .child(widgets::icon("chevron-down", 14., muted))
                .when(waiting > 0, |d| {
                    d.child(div().flex_none().size(dp(6.)).rounded_full().bg(dot))
                }),
        )
        .dropdown_menu(move |mut menu, _, _| {
            menu = menu.min_w(px(256.));
            for entry in &entries {
                let current = entry.id == shown;
                let (name, offline_label) = (entry.name.clone(), offline.clone());
                let (is_offline, awaiting, unread) = (entry.offline, entry.awaiting, entry.unread);
                let icon = if entry.id.is_none() {
                    "monitor"
                } else {
                    "server"
                };
                let (model, id) = (model.clone(), entry.id.clone());
                let count = awaiting + unread;
                let spoken = if is_offline {
                    format!("{name}, {offline_label}")
                } else if count > 0 {
                    format!("{name}, {count}")
                } else {
                    name.to_string()
                };
                menu = menu.item(
                    PopupMenuItem::element(move |_, cx| {
                        let count = awaiting + unread;
                        let role = if awaiting > 0 {
                            "warningForeground"
                        } else {
                            "infoForeground"
                        };
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(dp(8.))
                            .child(widgets::icon(icon, 14., theme::color(cx, "foreground")))
                            .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                            .when(is_offline, |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::color(cx, "mutedForeground"))
                                        .child(offline_label.clone()),
                                )
                            })
                            .when(!is_offline && count > 0, |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::color(cx, role))
                                        .child(count.to_string()),
                                )
                            })
                    })
                    .checked(current)
                    .accessibility_label(spoken)
                    .on_click(move |_, _, cx| {
                        let id = id.clone();
                        model.update(cx, |model, cx| {
                            model.act(cx, |store| store.switch_host(id, None))
                        });
                    }),
                );
            }
            let model = model.clone();
            menu.separator().item(
                PopupMenuItem::new(manage.clone())
                    .icon(widgets::lucide("settings"))
                    .on_click(move |_, _, cx| {
                        model.update(cx, |model, cx| {
                            model.act(cx, |store| {
                                store.navigate(Route::Settings(SettingsSection::Remote), false)
                            })
                        });
                    }),
            )
        });
    Some(button.into_any_element())
}

/// The saved host that answered but refuses this computer, if the shown one does.
pub fn refused(store: &Store) -> Option<(SavedHost, HostState)> {
    let state = store.host_check()?.state;
    if !matches!(state, HostState::Unpaired | HostState::Incompatible) {
        return None;
    }
    let id = store.host.as_deref()?;
    let host = store.hosts.iter().find(|host| host.id == id)?;
    Some((host.clone(), state))
}

/// What to do about a host that answered but would not let this computer in.
pub struct HostProblem {
    model: Entity<Model>,
    code: Entity<InputState>,
    busy: bool,
    _subscriptions: Vec<Subscription>,
}

impl HostProblem {
    pub fn new(model: Entity<Model>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = model.read(cx).store.tr("settings.hostCode");
        let code = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscriptions = vec![
            cx.observe(&model, |_, _, cx| cx.notify()),
            cx.subscribe_in(&code, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.pair(window, cx);
                }
                cx.notify();
            }),
        ];
        Self {
            model,
            code,
            busy: false,
            _subscriptions: subscriptions,
        }
    }

    /// What takes the keyboard while this screen covers the page.
    pub fn code_focus(&self, cx: &App) -> FocusHandle {
        self.code.read(cx).focus_handle(cx)
    }

    fn pair(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let code = self.code.read(cx).value().trim().to_owned();
        let Some((host, HostState::Unpaired)) = refused(&self.model.read(cx).store) else {
            return;
        };
        if code.is_empty() || self.busy {
            return;
        }
        self.busy = true;
        cx.notify();
        let params = json!({"address": host.address, "code": code});
        let answer = self.model.update(cx, |model, cx| {
            model.ask::<SavedHost>(cx, "hosts.add", params)
        });
        cx.spawn(async move |this, cx| {
            let Ok(answer) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                cx.notify();
                this.model.update(cx, |model, cx| {
                    model.act(cx, |store| match answer {
                        Ok(_) => store.reload_host(),
                        Err(error) => store.toast_error(error.message),
                    })
                });
            });
        })
        .detach();
    }
}

impl Render for HostProblem {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = &self.model.read(cx).store;
        let Some((host, state)) = refused(store) else {
            return div().into_any_element();
        };
        let unpaired = state == HostState::Unpaired;
        let name = host.name.as_str();
        let (title, body) = if unpaired {
            (
                store.trv("host.unpairedTitle", &[("host", name)]),
                store.tr("host.unpairedBody").to_owned(),
            )
        } else {
            let version = store
                .host_check()
                .and_then(|check| check.version.clone())
                .unwrap_or_else(|| "?".into());
            let local = store
                .device
                .as_ref()
                .map(|device| device.version.clone())
                .unwrap_or_default();
            (
                store.trv(
                    "host.incompatibleTitle",
                    &[("host", name), ("version", &version)],
                ),
                store.trv("host.incompatibleBody", &[("local", &local)]),
            )
        };
        let (back, connect, open) = (
            store.tr("host.back"),
            store.tr("settings.connectHost"),
            store.tr("host.openOwn"),
        );
        let empty = self.code.read(cx).value().trim().is_empty();
        let model = self.model.clone();
        let mut actions = div().flex().flex_wrap().justify_end().gap(dp(8.)).child(
            Button::new("host-back")
                .ghost()
                .small()
                .label(back)
                .on_click(move |_, _, cx| {
                    model.update(cx, |model, cx| {
                        model.act(cx, |store| store.switch_host(None, None))
                    });
                }),
        );
        actions = if unpaired {
            actions.child(
                Button::new("host-pair")
                    .primary()
                    .small()
                    .label(connect)
                    .loading(self.busy)
                    .disabled(empty || self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.pair(window, cx))),
            )
        } else {
            let address = host.address.clone();
            actions.child(
                Button::new("host-open")
                    .primary()
                    .small()
                    .label(open)
                    .on_click(move |_, _, cx| cx.open_url(&address)),
            )
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(dp(20.))
            .py(dp(40.))
            .child(
                div()
                    .w_full()
                    .max_w(dp(448.))
                    .flex()
                    .flex_col()
                    .gap(dp(16.))
                    .rounded(dp(16.))
                    .border_1()
                    .border_color(theme::color(cx, "border"))
                    .bg(theme::color(cx, "card").opacity(0.8))
                    .p(dp(24.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(dp(6.))
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme::color(cx, "mutedForeground"))
                                    .child(body),
                            ),
                    )
                    .when(unpaired, |d| {
                        d.child(Input::new(&self.code).disabled(self.busy))
                    })
                    .child(actions),
            )
            .into_any_element()
    }
}

//! An agent's own sign-in, as `components/SignIn.tsx` shows it, for every place that asks for
//! it. A device-code flow returns a link and a code that the user finishes elsewhere; they stay
//! on screen until the agent reports that it is signed in.

use std::time::Duration;

use gpui_kit::component::{
    Disableable as _, Sizable as _, Size,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use tokio::sync::oneshot;
use verre_client::agents::terminal_sign_in;
use verre_proto::{AgentInfo, AuthState, rpc::AuthenticateResult};

use super::{markdown, rows, widgets, widgets::dp};
use crate::{model::Model, theme};

/// The warning card around an agent's sign-in, above a message box or in place of a thread.
pub fn card(
    model: &Entity<Model>,
    agent_id: &str,
    sign_in: Entity<SignIn>,
    cx: &App,
) -> AnyElement {
    let store = &model.read(cx).store;
    let name = store
        .agents
        .iter()
        .find(|agent| agent.id == agent_id)
        .map_or_else(|| agent_id.to_owned(), |agent| agent.name.clone());
    let warning = theme::color(cx, "warning");
    div()
        .w_full()
        .flex()
        .items_start()
        .gap(dp(12.))
        .px(dp(16.))
        .py(dp(12.))
        .rounded(dp(12.))
        .border_1()
        .border_color(warning.opacity(0.4))
        .bg(theme::color(cx, "warningSurface").opacity(0.6))
        .text_color(theme::color(cx, "foreground"))
        .text_left()
        .child(
            div()
                .pt(dp(2.))
                .child(widgets::agent_icon(agent_id, 20., cx)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_start()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(store.tr("composer.needsSignIn")),
                )
                .child(
                    div()
                        .mt(dp(2.))
                        .text_xs()
                        .text_color(theme::color(cx, "mutedForeground"))
                        .child(store.trv("composer.signInHint", &[("agent", &name)])),
                )
                .child(div().mt(dp(10.)).w_full().child(sign_in)),
        )
        .into_any_element()
}

/// The agent is signed in, so whatever asked for it can go on.
pub struct SignedIn;

pub struct SignIn {
    model: Entity<Model>,
    agent_id: String,
    size: Size,
    pending: Option<String>,
    /// Counts sign-ins, so that one cancelled or replaced no longer has a say.
    attempt: usize,
    result: Option<AuthenticateResult>,
    checking: bool,
    copied: bool,
    _observe: Subscription,
    _activation: Subscription,
}

impl EventEmitter<SignedIn> for SignIn {}

impl SignIn {
    pub fn new(
        model: Entity<Model>,
        agent_id: String,
        size: Size,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let observe = cx.observe(&model, |this, _, cx| {
            if this.result.is_some() && this.signed_in(cx) {
                this.result = None;
                cx.emit(SignedIn);
            }
            cx.notify();
        });
        // A sign-in finished in the browser is noticed on the way back.
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            let waiting = this.result.is_some() && !this.signed_in(cx) && !this.remote(cx);
            if window.is_window_active() && waiting {
                this.check(false, cx);
            }
        });
        Self {
            model,
            agent_id,
            size,
            pending: None,
            attempt: 0,
            result: None,
            checking: false,
            copied: false,
            _observe: observe,
            _activation: activation,
        }
    }

    fn agent<'a>(&self, cx: &'a App) -> Option<&'a AgentInfo> {
        let store = &self.model.read(cx).store;
        store.agents.iter().find(|agent| agent.id == self.agent_id)
    }

    fn signed_in(&self, cx: &App) -> bool {
        self.agent(cx)
            .is_some_and(|agent| agent.auth.state == AuthState::Ok)
    }

    fn remote(&self, cx: &App) -> bool {
        let store = &self.model.read(cx).store;
        store.app.as_ref().is_some_and(|app| app.remote_client)
    }

    /// Detects the agents again; `done` also reports a sign-in that has happened.
    fn check(&mut self, done: bool, cx: &mut Context<Self>) {
        if self.checking {
            return;
        }
        self.checking = true;
        cx.notify();
        let (sender, answer) = oneshot::channel();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.refresh_agents(move |store, result| {
                    if let Err(error) = &result {
                        store.toast_error(error.clone());
                    }
                    let _ = sender.send(result.is_ok());
                })
            })
        });
        cx.spawn(async move |this, cx| {
            let refreshed = answer.await.unwrap_or(false);
            let _ = this.update(cx, |this, cx| {
                this.checking = false;
                if done && refreshed && this.signed_in(cx) {
                    cx.emit(SignedIn);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start(&mut self, method_id: String, cx: &mut Context<Self>) {
        self.attempt += 1;
        let attempt = self.attempt;
        self.pending = Some(method_id.clone());
        self.result = None;
        cx.notify();
        let params = json!({ "agentId": self.agent_id, "methodId": method_id });
        let answer = self.model.update(cx, |model, cx| {
            model.ask::<AuthenticateResult>(cx, "agents.authenticate", params)
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                if this.attempt != attempt {
                    if matches!(answer, Ok(Ok(_))) {
                        this.check(false, cx);
                    }
                    return;
                }
                this.pending = None;
                match answer {
                    Ok(Ok(result)) => {
                        let follow_up = result.url.is_some()
                            || result.code.is_some()
                            || result.message.is_some();
                        if follow_up {
                            this.result = Some(result);
                        }
                        this.check(!follow_up, cx);
                    }
                    Ok(Err(error)) => this.model.update(cx, |model, cx| {
                        model.act(cx, |store| store.toast_error(error.message))
                    }),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1200))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn copy_button(&self, id: &'static str, text: String, cx: &mut Context<Self>) -> Button {
        let label = self.model.read(cx).store.tr("common.copy");
        let icon = if self.copied { "check" } else { "copy" };
        widgets::icon_button_xs(id, icon, label, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.copy(text.clone(), cx)))
    }

    fn check_button(&self, id: &'static str, done: bool, cx: &mut Context<Self>) -> Button {
        let label = self.model.read(cx).store.tr("signin.check");
        Button::new(id)
            .with_size(self.size)
            .icon(widgets::lucide("refresh-cw"))
            .label(label)
            .loading(self.checking)
            .disabled(self.checking)
            .on_click(cx.listener(move |this, _, _, cx| this.check(done, cx)))
    }

    /// The command to run in a terminal, for an agent without methods of its own.
    fn terminal(&self, cx: &mut Context<Self>) -> Div {
        let command = terminal_sign_in(&self.agent_id);
        let hint = self.model.read(cx).store.tr("signin.terminalHint");
        let muted = theme::color(cx, "mutedForeground");
        let chip = command.map(|command| {
            div()
                .flex()
                .items_center()
                .gap(dp(6.))
                .pl(dp(10.))
                .pr(dp(4.))
                .py(dp(2.))
                .rounded(dp(6.))
                .border_1()
                .border_color(theme::color(cx, "border"))
                .bg(theme::color(cx, "background").opacity(0.8))
                .text_xs()
                .font_family(rows::mono(cx))
                .child(command)
                .child(self.copy_button("copy-command", command.to_owned(), cx))
        });
        div()
            .flex()
            .flex_col()
            .gap(dp(8.))
            .when(command.is_some(), |d| {
                d.child(div().text_xs().text_color(muted).child(hint))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(dp(8.))
                    .children(chip)
                    .child(self.check_button("check-signed-in", true, cx).outline()),
            )
    }

    /// What to do while the agent waits for a sign-in elsewhere, which may never come.
    fn waiting(&self, method: String, cx: &mut Context<Self>) -> Div {
        let store = &self.model.read(cx).store;
        let agent = self
            .agent(cx)
            .map_or_else(|| self.agent_id.clone(), |agent| agent.name.clone());
        let hint = store.trv("signin.inBrowser", &[("agent", &agent)]);
        let (again, cancel) = (store.tr("signin.restart"), store.tr("common.cancel"));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(dp(8.))
            .text_xs()
            .text_color(theme::color(cx, "mutedForeground"))
            .child(div().flex_1().min_w(dp(192.)).child(hint))
            .child(
                Button::new("sign-in-again")
                    .ghost()
                    .xsmall()
                    .icon(widgets::lucide("refresh-cw"))
                    .label(again)
                    .on_click(cx.listener(move |this, _, _, cx| this.start(method.clone(), cx))),
            )
            .child(
                Button::new("sign-in-cancel")
                    .ghost()
                    .xsmall()
                    .label(cancel)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.attempt += 1;
                        this.pending = None;
                        cx.notify();
                    })),
            )
    }

    /// The link and code of a flow that finishes outside Verre.
    fn follow_up(&self, result: &AuthenticateResult, cx: &mut Context<Self>) -> Div {
        let store = &self.model.read(cx).store;
        let agent = self
            .agent(cx)
            .map_or_else(|| self.agent_id.clone(), |agent| agent.name.clone());
        let waiting = store.trv("signin.waiting", &[("agent", &agent)]);
        let muted = theme::color(cx, "mutedForeground");
        let info = theme::color(cx, "infoForeground");
        let code = result.code.clone().map(|code| {
            div()
                .flex()
                .items_center()
                .gap(dp(8.))
                .child(
                    div()
                        .font_family(rows::mono(cx))
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(code.clone()),
                )
                .child(self.copy_button("copy-code", code, cx))
        });
        let link = result.url.clone().map(|url| {
            let target = url.clone();
            div()
                .id("sign-in-link")
                .flex()
                .items_center()
                .gap(dp(6.))
                .min_w_0()
                .cursor_pointer()
                .text_color(info)
                .hover(|s| s.underline())
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(rows::mono(cx))
                        .text_xs()
                        .child(url),
                )
                .child(widgets::icon("external-link", 14., info))
                .on_click(move |_, _, cx| markdown::open_link(&target, cx))
        });
        div()
            .flex()
            .flex_col()
            .gap(dp(8.))
            .px(dp(12.))
            .py(dp(10.))
            .rounded(dp(8.))
            .border_1()
            .border_color(theme::color(cx, "border"))
            .bg(theme::color(cx, "background").opacity(0.7))
            .text_sm()
            .when_some(result.message.clone(), |d, message| {
                d.child(div().text_color(muted).child(message))
            })
            .children(code)
            .children(link)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(8.))
                    .text_xs()
                    .text_color(muted)
                    .child(widgets::spinner().xsmall().color(muted))
                    .child(div().flex_1().child(waiting))
                    .child(
                        self.check_button("check-waiting", false, cx)
                            .ghost()
                            .xsmall(),
                    ),
            )
    }
}

impl Render for SignIn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = &self.model.read(cx).store;
        if self.remote(cx) {
            let hint = store.tr("remote.signInLocal");
            return div()
                .flex()
                .flex_col()
                .items_start()
                .gap(dp(8.))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::color(cx, "mutedForeground"))
                        .child(hint),
                )
                .child(self.check_button("check-signed-in", true, cx).outline());
        }
        let methods = self
            .agent(cx)
            .map(|agent| agent.auth.methods.clone())
            .unwrap_or_default();
        if methods.is_empty() {
            return self.terminal(cx);
        }
        let signing_in = store.tr("composer.signingIn");
        let pending = self.pending.clone();
        let buttons: Vec<Button> = methods
            .into_iter()
            .enumerate()
            .map(|(index, method)| {
                let running = pending.as_deref() == Some(method.id.as_str());
                let label = if running {
                    SharedString::from(signing_in)
                } else {
                    method.name.clone().into()
                };
                let id = method.id.clone();
                let button = Button::new(ElementId::Name(format!("sign-in:{}", method.id).into()))
                    .with_size(self.size)
                    .icon(widgets::lucide("log-in"))
                    .label(label)
                    .loading(running)
                    .disabled(running)
                    .when_some(method.description, |button, text| button.tooltip(text))
                    .on_click(cx.listener(move |this, _, _, cx| this.start(id.clone(), cx)));
                if index == 0 {
                    button.primary()
                } else {
                    button.outline()
                }
            })
            .collect();
        let follow_up = self.result.clone().map(|r| self.follow_up(&r, cx));
        let waiting = pending.map(|method| self.waiting(method, cx));
        div()
            .flex()
            .flex_col()
            .gap(dp(10.))
            .child(div().flex().flex_wrap().gap(dp(8.)).children(buttons))
            .children(waiting)
            .children(follow_up)
    }
}

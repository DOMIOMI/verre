//! Agents: one card per agent with its switch, limits, sign-in and launch options, then the
//! user's own ACP agents.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use gpui_kit::component::{
    Disableable as _, Sizable as _, Size,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};
use tokio::sync::oneshot;
use verre_client::{
    agents::{self, AuthBadge, CustomDraft},
    format::{display_path, short_version},
    limits::{self, Level, Reset},
    store::Store,
};
use verre_proto::{AgentInfo, AuthState, rpc::CustomAcpAgent};

use super::{
    SettingsView, can_manage,
    parts::{Tone, badge, group, section_title},
};
use crate::{
    model::now_ms,
    theme,
    ui::{dialogs, rows, sign_in::SignIn, widgets, widgets::dp},
};

#[derive(Default)]
pub(super) struct State {
    show_more: bool,
    /// Cards with their launch options unfolded.
    unfolded: HashSet<String>,
    drafts: HashMap<String, Draft>,
    sign_ins: HashMap<String, Entity<SignIn>>,
    custom: Option<CustomForm>,
    /// Keeps the countdowns of the limits current.
    tick: Option<Task<()>>,
}

/// The launch options being edited. A field follows the saved text and keeps an edit until that
/// text itself changes.
struct Draft {
    binary: Entity<InputState>,
    args: Entity<TextareaState>,
    env: Entity<TextareaState>,
    saved: [String; 3],
}

struct CustomForm {
    original: Option<String>,
    name: Entity<InputState>,
    command: Entity<InputState>,
    args: Entity<TextareaState>,
    env: Entity<TextareaState>,
    _subscriptions: Vec<Subscription>,
}

impl CustomForm {
    fn draft(&self, cx: &App) -> CustomDraft {
        CustomDraft {
            original: self.original.clone(),
            name: self.name.read(cx).value().to_string(),
            command: self.command.read(cx).value().to_string(),
            args: self.args.read(cx).value().to_string(),
            env: self.env.read(cx).value().to_string(),
        }
    }
}

/// The custom agents and the ids a new one may not take.
fn custom_context(store: &Store) -> (Vec<CustomAcpAgent>, Vec<String>) {
    let builtin = store
        .app
        .as_ref()
        .map(|app| app.builtin_agent_ids.as_slice())
        .unwrap_or_default();
    let settings = store.settings.as_ref();
    (
        settings
            .map(|s| s.custom_acp_agents.clone())
            .unwrap_or_default(),
        agents::reserved_ids(&store.agents, builtin, settings),
    )
}

fn labelled(label: SharedString, field: impl IntoElement, hint: Option<Div>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(dp(6.))
        .min_w_0()
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label))
        .child(field)
        .children(hint)
}

/// The environment hint, naming the lines that would be dropped.
fn env_note(store: &Store, hint: SharedString, text: &str, cx: &App) -> Div {
    let bad: Vec<String> = agents::bad_env_lines(text)
        .iter()
        .map(usize::to_string)
        .collect();
    let mut note = div()
        .flex()
        .flex_col()
        .gap(dp(2.))
        .child(small_hint(hint, cx));
    if !bad.is_empty() {
        note = note.child(
            div()
                .text_xs()
                .text_color(theme::color(cx, "errorForeground"))
                .child(store.trv("settings.envBadLines", &[("lines", &bad.join(", "))])),
        );
    }
    note
}

fn small_hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(theme::color(cx, "mutedForeground"))
        .child(text.into())
}

fn columns(left: Div, right: Div) -> Div {
    div()
        .flex()
        .items_start()
        .gap(dp(12.))
        .child(left.flex_1())
        .child(right.flex_1())
}

impl SettingsView {
    /// Starts the page afresh, as mounting it does.
    pub(super) fn enter_agents(&mut self, cx: &mut Context<Self>) {
        self.agents.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
    }

    /// Saves one custom agent, or removes it, and closes the form if that was what saved. Each is
    /// saved on its own, so two windows never undo each other.
    fn save_custom(&mut self, id: &str, entry: Option<CustomAcpAgent>, cx: &mut Context<Self>) {
        let (sender, saved) = oneshot::channel();
        let close = entry.is_some();
        let patch = json!({ "customAcpAgents": { id: entry } });
        self.act(cx, |store| {
            store.update_settings(patch, move |_, ok| {
                let _ = sender.send(ok);
            })
        });
        if !close {
            return;
        }
        cx.spawn(async move |this, cx| {
            if saved.await != Ok(true) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.agents.custom = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn submit_custom(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.agents.custom else {
            return;
        };
        let draft = form.draft(cx);
        let (list, reserved) = custom_context(&self.model.read(cx).store);
        if draft.is_valid(&reserved, &list) {
            self.save_custom(&draft.id(), Some(draft.entry()), cx);
        }
    }

    fn open_custom(&mut self, draft: CustomDraft, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| InputState::new(window, cx).default_value(draft.name.clone()));
        let command = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("my-agent")
                .default_value(draft.command.clone())
        });
        let area = |text: &str, window: &mut Window, cx: &mut Context<Self>| {
            let text = text.to_owned();
            cx.new(|cx| TextareaState::new(window, cx).rows(3).default_value(text))
        };
        let args = area(&draft.args, window, cx);
        let env = area(&draft.env, window, cx);
        let mut subscriptions = Vec::new();
        // Enter in a single line submits; every edit updates the id and the Save button.
        for input in [&name, &command] {
            subscriptions.push(cx.subscribe(input, |this, _, event, cx| match event {
                InputEvent::PressEnter { .. } => this.submit_custom(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }));
        }
        for text in [&args, &env] {
            subscriptions.push(cx.subscribe(text, |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        name.update(cx, |input, cx| input.focus(window, cx));
        if draft.original.is_none() {
            // The form opens at the end of the page.
            self.scroll.scroll_to_bottom();
        }
        self.agents.custom = Some(CustomForm {
            original: draft.original,
            name,
            command,
            args,
            env,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    /// The fields of one card's launch options, following what is saved.
    fn draft(
        &mut self,
        agent: &AgentInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (
        Entity<InputState>,
        Entity<TextareaState>,
        Entity<TextareaState>,
    ) {
        let settings = self.model.read(cx).store.settings.as_ref();
        let saved = agents::agent_settings(settings, &agent.id);
        let texts = [
            saved.binary_path.unwrap_or_default(),
            saved.extra_args.join("\n"),
            agents::env_text(&saved.env),
        ];
        if !self.agents.drafts.contains_key(&agent.id) {
            let placeholder = display_path(agent.path.as_deref()).to_owned();
            let [binary, args, env] = texts.clone();
            let binary = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(binary)
            });
            let args = cx.new(|cx| TextareaState::new(window, cx).rows(3).default_value(args));
            let env = cx.new(|cx| TextareaState::new(window, cx).rows(3).default_value(env));
            // Lines that would be dropped are named as they are typed.
            cx.subscribe(&env, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
            self.agents.drafts.insert(
                agent.id.clone(),
                Draft {
                    binary,
                    args,
                    env,
                    saved: texts.clone(),
                },
            );
        }
        let draft = self.agents.drafts.get_mut(&agent.id).expect("just added");
        let [binary, args, env] = texts;
        if draft.saved[0] != binary {
            draft.saved[0] = binary.clone();
            draft
                .binary
                .update(cx, |field, cx| field.set_value(binary, window, cx));
        }
        if draft.saved[1] != args {
            draft.saved[1] = args.clone();
            draft
                .args
                .update(cx, |field, cx| field.set_value(args, window, cx));
        }
        if draft.saved[2] != env {
            draft.saved[2] = env.clone();
            draft
                .env
                .update(cx, |field, cx| field.set_value(env, window, cx));
        }
        (draft.binary.clone(), draft.args.clone(), draft.env.clone())
    }

    fn save_launch(&mut self, agent_id: &str, cx: &mut Context<Self>) {
        let Some(draft) = self.agents.drafts.get(agent_id) else {
            return;
        };
        let store = &self.model.read(cx).store;
        let saved = agents::agent_settings(store.settings.as_ref(), agent_id);
        let patch = agents::launch_patch(
            agent_id,
            &saved,
            &draft.binary.read(cx).value(),
            &draft.args.read(cx).value(),
            &draft.env.read(cx).value(),
        );
        self.patch(patch, cx);
    }

    fn card_header(
        &mut self,
        agent: &AgentInfo,
        custom: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = &self.model.read(cx).store;
        let enabled = agents::agent_settings(store.settings.as_ref(), &agent.id).enabled;
        let manage = can_manage(store);
        let muted = theme::color(cx, "mutedForeground");
        let mono = rows::mono(cx);

        let auth = if agent.installed {
            agents::auth_badge(&agent.auth).map(|kind| match kind {
                AuthBadge::Via(provider) => badge(Tone::Info, cx)
                    .child(store.trv("settings.via", &[("provider", provider)])),
                AuthBadge::SignedIn(account) => badge(Tone::Success, cx).child(
                    account.map_or_else(|| store.tr("settings.authOk").to_owned(), str::to_owned),
                ),
                AuthBadge::Required => badge(Tone::Warning, cx)
                    .child(widgets::icon(
                        "key-round",
                        12.,
                        theme::color(cx, "warningForeground"),
                    ))
                    .child(store.tr("settings.authRequired")),
            })
        } else {
            Some(badge(Tone::Error, cx).child(store.tr("settings.notInstalled")))
        };
        let version = agent.version.clone().map(|version| {
            widgets::with_tooltip(
                div()
                    .id(ElementId::Name(format!("version:{}", agent.id).into()))
                    .text_xs()
                    .text_color(muted)
                    .child(short_version(&version).to_owned()),
                version,
            )
        });
        let title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(dp(8.))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(agent.name.clone()),
            )
            .children(version)
            .when(custom, |d| {
                d.child(badge(Tone::Outline, cx).child(store.tr("settings.customAgent")))
            })
            .when(!enabled, |d| {
                d.child(badge(Tone::Secondary, cx).child(store.tr("settings.disabled")))
            })
            .children(auth);
        let routing = agent.auth.provider.as_deref().map(|provider| {
            let mut text = store.trv("settings.routing", &[("provider", provider)]);
            if let Some(endpoint) = &agent.auth.endpoint {
                text = format!("{text} · {endpoint}");
            }
            if let Some(account) = &agent.auth.account {
                let local = store.trv("settings.localSignIn", &[("account", account)]);
                text = format!("{text} · {local}");
            }
            div().truncate().text_xs().text_color(muted).child(text)
        });
        let path = display_path(agent.path.as_deref());
        let path = widgets::with_tooltip(
            div()
                .id(ElementId::Name(format!("path:{}", agent.id).into()))
                .truncate()
                .font_family(mono)
                .text_size(rems(11. / 16.))
                .text_color(muted)
                .child(if path.is_empty() {
                    "—".to_owned()
                } else {
                    path.to_owned()
                }),
            agent.path.clone().unwrap_or_default(),
        );
        let id = agent.id.clone();
        let label = store.tr("settings.enabled");
        let toggle = gpui_kit::component::switch::Switch::new(ElementId::Name(
            format!("enabled:{}", agent.id).into(),
        ))
        .checked(enabled)
        .disabled(!manage)
        .accessibility_label(format!("{label} {}", agent.name))
        .on_click(cx.listener(move |this, on: &bool, _, cx| {
            let mut changed = serde_json::Map::new();
            changed.insert(id.clone(), json!({ "enabled": on }));
            this.patch(json!({ "agents": Value::Object(changed) }), cx);
        }));
        div()
            .flex()
            .items_center()
            .gap(dp(12.))
            .px(dp(16.))
            .py(dp(12.))
            .child(widgets::agent_icon(&agent.id, 24., cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(dp(2.))
                    .child(title)
                    .children(routing)
                    .child(path)
                    .when_some(agent.error.clone(), |d, error| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(theme::color(cx, "errorForeground"))
                                .child(error),
                        )
                    }),
            )
            .child(toggle)
            .into_any_element()
    }

    fn card_limits(&self, agent: &AgentInfo, cx: &App) -> AnyElement {
        let store = &self.model.read(cx).store;
        let used = store.ui.usage_shows_used;
        let now = now_ms();
        let source = limits::source(None, Some(agent));
        let muted = theme::color(cx, "mutedForeground");
        let span = |span: limits::Span| store.trv(span.key, &[("n", &span.n.to_string())]);
        let bars = source.limits.iter().map(|limit| {
            let percent = limits::percent(limit, used);
            let (bar, text) = match limits::level(limit) {
                Level::Error => (theme::color(cx, "error"), theme::color(cx, "error")),
                Level::Warning => (theme::color(cx, "warning"), theme::color(cx, "warning")),
                Level::Normal => (muted.opacity(0.6), muted),
            };
            let label =
                limits::short_label(&limit.label, source.limits.iter().map(|l| l.label.as_str()));
            let reset = limits::reset(limit, now).map(|reset| match reset {
                Reset::Done => store.tr("usage.reset").to_owned(),
                Reset::In(after) => store.trv("usage.resetsIn", &[("time", &span(after))]),
            });
            let share = store.trv(
                if used {
                    "usage.used"
                } else {
                    "usage.remaining"
                },
                &[("n", &percent.to_string())],
            );
            div()
                .flex()
                .flex_col()
                .gap(dp(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(dp(12.))
                        .text_xs()
                        .child(widgets::with_tooltip(
                            div()
                                .id(ElementId::Name(
                                    format!("limit:{}:{}", agent.id, limit.label).into(),
                                ))
                                .w(dp(96.))
                                .flex_none()
                                .truncate()
                                .text_color(muted)
                                .child(label),
                            limit.label.clone(),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h(dp(4.))
                                .rounded_full()
                                .overflow_hidden()
                                .bg(theme::color(cx, "muted"))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(percent as f32 / 100.))
                                        .rounded_full()
                                        .bg(bar),
                                ),
                        )
                        .child(
                            div()
                                .w(dp(80.))
                                .flex_none()
                                .flex()
                                .justify_end()
                                .text_color(text)
                                .child(share),
                        )
                        .child(
                            div()
                                .w(dp(112.))
                                .flex_none()
                                .flex()
                                .justify_end()
                                .truncate()
                                .text_color(muted.opacity(0.8))
                                .children(reset),
                        ),
                )
                .when_some(limit.detail.clone(), |d, detail| {
                    d.child(
                        div()
                            .text_size(rems(11. / 16.))
                            .text_color(muted.opacity(0.75))
                            .child(detail),
                    )
                })
        });
        let mut footer: Vec<String> = source.source.map(str::to_owned).into_iter().collect();
        if let Some(age) = limits::age(source.updated_at, now) {
            footer.push(age.map_or_else(
                || store.tr("usage.updatedNow").to_owned(),
                |age| store.trv("usage.updated", &[("time", &span(age))]),
            ));
        }
        if let Some(provider) = source.provider {
            footer.push(store.trv("usage.viaLocal", &[("provider", provider)]));
        }
        div()
            .flex()
            .flex_col()
            .gap(dp(6.))
            .px(dp(16.))
            .py(dp(10.))
            .children(bars)
            .when(!footer.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(rems(11. / 16.))
                        .text_color(muted.opacity(0.8))
                        .child(footer.join(" · ")),
                )
            })
            .into_any_element()
    }

    fn card_sign_in(
        &mut self,
        agent: &AgentInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let model = self.model.clone();
        let view = self
            .agents
            .sign_ins
            .entry(agent.id.clone())
            .or_insert_with(|| {
                let id = agent.id.clone();
                cx.new(|cx| SignIn::new(model, id, Size::XSmall, window, cx))
            })
            .clone();
        let store = &self.model.read(cx).store;
        let required = agent.auth.state == AuthState::Required;
        let hint = store.trv(
            if required {
                "composer.signInHint"
            } else {
                "settings.signInOptional"
            },
            &[("agent", &agent.name)],
        );
        div()
            .flex()
            .flex_col()
            .gap(dp(8.))
            .px(dp(16.))
            .py(dp(10.))
            .when(required, |d| {
                d.bg(theme::color(cx, "warningSurface").opacity(0.5))
            })
            .child(small_hint(hint, cx))
            .child(view)
            .into_any_element()
    }

    fn card_options(
        &mut self,
        agent: &AgentInfo,
        read_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let open = self.agents.unfolded.contains(&agent.id);
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let title = format!(
            "{} · {} · {}",
            store.tr("settings.binaryOverride"),
            store.tr("settings.extraArgs"),
            store.tr("settings.env")
        );
        let [
            binary_label,
            binary_hint,
            args_label,
            args_hint,
            env_label,
            env_hint,
            save,
        ] = [
            "settings.binaryOverride",
            "settings.binaryOverrideHint",
            "settings.extraArgs",
            "settings.extraArgsHint",
            "settings.env",
            "settings.envHint",
            "common.save",
        ]
        .map(t);
        let muted = theme::color(cx, "mutedForeground");
        let (accent, foreground) = (theme::color(cx, "accent"), theme::color(cx, "foreground"));
        let id = agent.id.clone();
        let spoken = format!("{} · {title}", agent.name);
        let disclosure = div()
            .id(ElementId::Name(format!("options:{}", agent.id).into()))
            .when(!read_only, |d| {
                let (view, id) = (cx.weak_entity(), agent.id.clone());
                widgets::disclosure(d, open, move |cx| {
                    let _ = view.update(cx, |this, cx| {
                        if !this.agents.unfolded.remove(&id) {
                            this.agents.unfolded.insert(id.clone());
                        }
                        cx.notify();
                    });
                })
                .aria_label(spoken)
                .tab_index(0)
                .focus_visible(|s| s.bg(accent))
            })
            .flex()
            .items_center()
            .gap(dp(8.))
            .px(dp(16.))
            .py(dp(8.))
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(muted)
            .child(widgets::icon(
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                14.,
                muted,
            ))
            .child(div().flex_1().min_w_0().child(title))
            .when(read_only, |d| d.opacity(0.6))
            .when(!read_only, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(accent.opacity(0.5)).text_color(foreground))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.agents.unfolded.remove(&id) {
                            this.agents.unfolded.insert(id.clone());
                        }
                        cx.notify();
                    }))
            })
            .into_any_element();
        if !open {
            return vec![disclosure];
        }
        let (binary, args, env) = self.draft(agent, window, cx);
        let mono = rows::mono(cx);
        let id = agent.id.clone();
        let typed = env.read(cx).value().to_string();
        let droppable = !agents::bad_env_lines(&typed).is_empty();
        let env_note = env_note(&self.model.read(cx).store, env_hint, &typed, cx);
        let fields = div()
            .flex()
            .flex_col()
            .gap(dp(12.))
            .px(dp(16.))
            .py(dp(12.))
            .child(labelled(
                binary_label,
                div()
                    .font_family(mono.clone())
                    .text_xs()
                    .child(Input::new(&binary).small()),
                Some(small_hint(binary_hint, cx)),
            ))
            .child(columns(
                labelled(
                    args_label,
                    div()
                        .font_family(mono.clone())
                        .text_xs()
                        .child(Textarea::new(&args)),
                    Some(small_hint(args_hint, cx)),
                ),
                labelled(
                    env_label,
                    div().font_family(mono).text_xs().child(Textarea::new(&env)),
                    Some(env_note),
                ),
            ))
            .child(
                div().flex().justify_end().child(
                    Button::new(ElementId::Name(format!("save:{}", agent.id).into()))
                        .primary()
                        .small()
                        .label(save)
                        .disabled(droppable)
                        .on_click(cx.listener(move |this, _, _, cx| this.save_launch(&id, cx))),
                ),
            )
            .into_any_element();
        vec![disclosure, fields]
    }

    fn agent_card(
        &mut self,
        agent: &AgentInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = &self.model.read(cx).store;
        let builtin = store
            .app
            .as_ref()
            .map(|app| app.builtin_agent_ids.as_slice())
            .unwrap_or_default();
        let custom = agents::is_custom(&agent.id, builtin, store.settings.as_ref());
        let read_only = store.app.as_ref().is_some_and(|app| app.remote_client);
        let limited = agent.installed && !agent.rate_limits.is_empty();
        let mut parts = vec![self.card_header(agent, custom, cx)];
        if limited {
            parts.push(self.card_limits(agent, cx));
        }
        if agents::offers_sign_in(agent) {
            parts.push(self.card_sign_in(agent, window, cx));
        }
        parts.extend(self.card_options(agent, read_only, window, cx));
        group(parts, cx).into_any_element()
    }

    /// Removing forgets the command, arguments and variables, so it asks first.
    fn ask_remove_custom(
        &mut self,
        name: &str,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = &self.model.read(cx).store;
        let title = store.trv("custom.removeTitle", &[("name", name)]);
        let body = store.tr("custom.removeBody").to_owned();
        let (cancel, remove) = (store.tr("common.cancel"), store.tr("custom.remove"));
        let view = cx.weak_entity();
        dialogs::confirm(
            title,
            body,
            cancel,
            remove,
            true,
            window,
            cx,
            move |_, cx| {
                let _ = view.update(cx, |this, cx| this.save_custom(&id, None, cx));
            },
        );
    }

    fn custom_form(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.agents.custom.as_ref()?;
        let draft = form.draft(cx);
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let (list, reserved) = custom_context(store);
        let id = draft.id();
        let mut id_line = format!("id: {}", if id.is_empty() { "—" } else { &id });
        if draft.clashes(&reserved, &list) {
            id_line = format!("{id_line} · {}", store.tr("custom.idTaken"));
        }
        let valid = draft.is_valid(&reserved, &list);
        let missing = draft
            .missing(&reserved, &list)
            .map(|key| SharedString::from(store.tr(key)));
        let [
            name_label,
            command_label,
            args_label,
            args_hint,
            env_label,
            env_hint,
            cancel,
            save,
        ] = [
            "custom.name",
            "custom.command",
            "settings.extraArgs",
            "settings.extraArgsHint",
            "settings.env",
            "settings.envHint",
            "common.cancel",
            "common.save",
        ]
        .map(t);
        let env_note = env_note(store, env_hint, &draft.env, cx);
        let mono = rows::mono(cx);
        let id_line = div()
            .font_family(mono.clone())
            .text_size(rems(11. / 16.))
            .text_color(theme::color(cx, "mutedForeground"))
            .child(id_line);
        let area = |state: &Entity<TextareaState>| {
            div()
                .font_family(mono.clone())
                .text_xs()
                .child(Textarea::new(state))
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(dp(12.))
                .px(dp(16.))
                .py(dp(16.))
                .child(columns(
                    labelled(name_label, Input::new(&form.name), Some(id_line)),
                    labelled(
                        command_label,
                        div()
                            .font_family(mono.clone())
                            .text_xs()
                            .child(Input::new(&form.command)),
                        None,
                    ),
                ))
                .child(columns(
                    labelled(
                        args_label,
                        area(&form.args),
                        Some(small_hint(args_hint, cx)),
                    ),
                    labelled(env_label, area(&form.env), Some(env_note)),
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_end()
                        .gap(dp(8.))
                        .children(missing.map(|missing| {
                            div()
                                .mr_auto()
                                .text_xs()
                                .text_color(theme::color(cx, "mutedForeground"))
                                .child(missing)
                        }))
                        .child(Button::new("custom-cancel").ghost().label(cancel).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.agents.custom = None;
                                cx.notify();
                            }),
                        ))
                        .child(
                            Button::new("custom-save")
                                .primary()
                                .label(save)
                                .disabled(!valid)
                                .on_click(cx.listener(|this, _, _, cx| this.submit_custom(cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    fn custom_agents(&mut self, read_only: bool, cx: &mut Context<Self>) -> AnyElement {
        let form = self.custom_form(cx);
        let editing = self.agents.custom.as_ref().map(|f| f.original.clone());
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let (list, _) = custom_context(store);
        let builtin = store
            .app
            .as_ref()
            .map(|app| app.builtin_agent_ids.clone())
            .unwrap_or_default();
        let agents_in_list: Vec<String> = store
            .agents
            .iter()
            .filter(|agent| !agents::is_custom(&agent.id, &builtin, store.settings.as_ref()))
            .map(|agent| agent.id.clone())
            .collect();
        let detected: Vec<String> = store.agents.iter().map(|a| a.id.clone()).collect();
        let [title, hint, add, none, shadowed, rename, remove, checking] = [
            "custom.title",
            "custom.hint",
            "custom.add",
            "custom.none",
            "custom.shadowed",
            "thread.rename",
            "custom.remove",
            "update.checking",
        ]
        .map(t);
        let muted = theme::color(cx, "mutedForeground");
        let mono = rows::mono(cx);
        let mut entries: Vec<AnyElement> = Vec::new();
        if list.is_empty() && form.is_none() {
            entries.push(
                div()
                    .px(dp(16.))
                    .py(dp(12.))
                    .text_sm()
                    .text_color(muted)
                    .child(none)
                    .into_any_element(),
            );
        }
        for agent in &list {
            if editing
                .as_ref()
                .is_some_and(|original| original.as_deref() == Some(agent.id.as_str()))
            {
                continue;
            }
            // Built-in ids, and detected agents of the same id, have taken the entry's place.
            let taken = builtin.contains(&agent.id) || agents_in_list.contains(&agent.id);
            let command = std::iter::once(&agent.command)
                .chain(&agent.args)
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");
            let actions = (!read_only).then(|| {
                let edit = agent.clone();
                let id = agent.id.clone();
                let name = agent.name.clone();
                div()
                    .flex()
                    .gap(dp(4.))
                    .child(
                        widgets::icon_button(
                            ElementId::Name(format!("custom-edit:{}", agent.id).into()),
                            "pencil",
                            rename.clone(),
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.open_custom(CustomDraft::edit(&edit), window, cx)
                            },
                        )),
                    )
                    .child(
                        widgets::icon_button(
                            ElementId::Name(format!("custom-remove:{}", agent.id).into()),
                            "trash",
                            remove.clone(),
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.ask_remove_custom(&name, id.clone(), window, cx);
                            },
                        )),
                    )
            });
            entries.push(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(12.))
                    .px(dp(16.))
                    .py(dp(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(dp(8.))
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(agent.name.clone())
                                    .when(taken, |d| {
                                        d.child(badge(Tone::Warning, cx).child(shadowed.clone()))
                                    })
                                    .when(!detected.contains(&agent.id), |d| {
                                        d.child(badge(Tone::Secondary, cx).child(checking.clone()))
                                    }),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(mono.clone())
                                    .text_size(rems(11. / 16.))
                                    .text_color(muted)
                                    .child(command),
                            ),
                    )
                    .children(actions)
                    .into_any_element(),
            );
        }
        entries.extend(form);
        let add = (self.agents.custom.is_none() && !read_only).then(|| {
            Button::new("custom-add")
                .outline()
                .small()
                .icon(widgets::lucide("plus"))
                .label(add)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_custom(CustomDraft::new(), window, cx)
                }))
        });
        div()
            .mt(dp(24.))
            .child(
                div()
                    .mb(dp(12.))
                    .px(dp(16.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(dp(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(small_hint(hint, cx)),
                    )
                    .children(add),
            )
            .child(group(entries, cx))
            .into_any_element()
    }

    pub(super) fn agents_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let builtin = store
            .app
            .as_ref()
            .map(|app| app.builtin_agent_ids.clone())
            .unwrap_or_default();
        let (used, more) = agents::grouped(&store.agents, &builtin, store.settings.as_ref());
        let used: Vec<AgentInfo> = used.into_iter().cloned().collect();
        let more: Vec<AgentInfo> = more.into_iter().cloned().collect();
        let refreshing = store.agents_loading;
        let manage = can_manage(store);
        let read_only = store.app.as_ref().is_some_and(|app| app.remote_client);
        let [title, refresh, read_only_note] = [
            "settings.agents",
            "settings.refreshAgents",
            "settings.remoteReadOnly",
        ]
        .map(t);
        let more_label = store.trv("settings.moreAgents", &[("n", &more.len().to_string())]);
        let expanded = self.agents.show_more || used.is_empty();
        let muted = theme::color(cx, "mutedForeground");
        let foreground = theme::color(cx, "foreground");

        let detect = Button::new("detect-again")
            .outline()
            .small()
            .icon(widgets::lucide("refresh-cw"))
            .label(refresh)
            .loading(refreshing)
            .disabled(refreshing)
            .on_click(cx.listener(|this, _, _, cx| this.act(cx, |store| store.fetch_agents(true))))
            .into_any_element();
        let mut cards = div().flex().flex_col().gap(dp(12.));
        for agent in &used {
            cards = cards.child(self.agent_card(agent, window, cx));
        }
        let mut page = div()
            .flex()
            .flex_col()
            .child(section_title(title, Some(detect)));
        if !manage {
            page = page.child(small_hint(read_only_note, cx).mb(dp(12.)).px(dp(16.)));
        }
        page = page.child(cards);
        if !more.is_empty() {
            let toggle = div()
                .id("more-agents")
                .flex()
                .items_center()
                .gap(dp(8.))
                .py(dp(6.))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted)
                .cursor_pointer()
                .hover(move |s| s.text_color(foreground))
                .child(widgets::icon(
                    if expanded {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    14.,
                    muted,
                ))
                .child(more_label)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.agents.show_more = !this.agents.show_more;
                    cx.notify();
                }));
            let mut section = div().mt(dp(16.)).child(toggle);
            if expanded {
                let mut rest = div().mt(dp(8.)).flex().flex_col().gap(dp(12.));
                for agent in &more {
                    rest = rest.child(self.agent_card(agent, window, cx));
                }
                section = section.child(rest);
            }
            page = page.child(section);
        }
        page.child(self.custom_agents(read_only, cx))
            .into_any_element()
    }
}

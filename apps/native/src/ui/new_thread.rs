//! Starting a thread: agent, folder and settings around the message box.

use gpui_kit::component::{
    Sizable as _, Size,
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenuItem},
    popover::Popover,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    format::{path_key, project_place, short_version, tilde_path},
    sidebar::is_quick_chat_folder,
    store::{Route, SendKind, SettingsSection, compose_key},
};
use verre_proto::AuthState;

use super::widgets::dp;
use super::{
    chrome,
    composer::{Composer, ComposerEvent, Spec},
    dialogs,
    drawer::path_label,
    hosts,
    project_menu::ProjectMenu,
    rows,
    sign_in::{self, SignIn},
    usage,
    voice::VoiceControl,
    widgets,
};
use crate::{model::Model, theme};

pub struct NewThreadView {
    model: Entity<Model>,
    project: Option<String>,
    agent: Option<String>,
    composer: Entity<Composer>,
    projects: Option<Entity<ProjectMenu>>,
    sign_in: Option<(String, Entity<SignIn>)>,
    _subscriptions: Vec<Subscription>,
}

fn spec(model: &Model) -> Spec {
    let store = &model.store;
    let cwd = store.new_thread_cwd();
    let agent = store.new_thread_agent();
    let agent_id = agent.map(|a| a.id.clone()).unwrap_or_default();
    Spec {
        key: compose_key(cwd.as_deref()),
        kind: SendKind::Start {
            agent_id: agent_id.clone(),
            cwd: cwd.clone().unwrap_or_default(),
            options: store.start_options(),
        },
        thread: None,
        cwd,
        agent_name: agent.map_or_else(|| store.tr("composer.agent").to_owned(), |a| a.name.clone()),
        agent_id,
        options: store.new_thread_options(),
        commands: store.new_thread.commands.clone(),
        defaults: store.new_option_defaults().clone(),
        blocked: store.new_thread_blocked(),
        read_only: agent.is_none(),
    }
}

impl NewThreadView {
    pub fn new(
        model: Entity<Model>,
        project: Option<String>,
        agent: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (p, a) = (project.clone(), agent.clone());
        model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.show_new_thread(p.as_deref(), a.as_deref())
            })
        });
        let initial = spec(model.read(cx));
        let composer = cx.new(|cx| Composer::new(model.clone(), initial, window, cx));
        let weak = cx.weak_entity();
        composer.update(cx, |composer, _| {
            composer.leading = Some(std::rc::Rc::new(move |_, cx| {
                weak.update(cx, |this, cx| this.leading(cx))
                    .unwrap_or_default()
            }));
        });
        // The box draws what `leading` returns, so it redraws whenever this view does.
        cx.observe_self(|this, cx| this.composer.update(cx, |_, cx| cx.notify()))
            .detach();
        let subscriptions = vec![
            cx.observe_in(&model, window, |this, _, window, cx| this.sync(window, cx)),
            cx.subscribe(&composer, |this, _, event: &ComposerEvent, cx| {
                let ComposerEvent::Option { id, value } = event;
                let (id, value) = (id.clone(), value.clone());
                this.model.update(cx, |model, cx| {
                    model.act(cx, |store| store.choose_new_option(&id, &value))
                });
            }),
        ];
        let mut this = Self {
            model,
            project,
            agent,
            composer,
            projects: None,
            sign_in: None,
            _subscriptions: subscriptions,
        };
        this.sync(window, cx);
        this.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
        this
    }

    pub fn set_route(
        &mut self,
        project: Option<String>,
        agent: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if project != self.project || agent != self.agent {
            self.project = project;
            self.agent = agent;
            self.sync(window, cx);
            // Another folder's draft is shown; typing goes on in it.
            self.focus_composer(window, cx);
        }
    }

    pub fn voice(&self, cx: &App) -> Option<Entity<VoiceControl>> {
        self.composer.read(cx).voice()
    }

    pub fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (project, agent) = (self.project.clone(), self.agent.clone());
        let model = self.model.read(cx);
        if model.store.composing().is_none() {
            return;
        }
        let worktree_cwd = model.store.new_thread_cwd().filter(|cwd| {
            !model.store.missing_folder()
                && !is_quick_chat_folder(cwd, &model.store.projects, model.store.app.as_ref())
                && !model.store.worktrees.contains_key(cwd)
        });
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.show_new_thread(project.as_deref(), agent.as_deref());
                if let Some(cwd) = worktree_cwd {
                    store.refresh_worktrees(&cwd);
                }
            })
        });
        let next = spec(self.model.read(cx));
        self.composer
            .update(cx, |composer, cx| composer.set_spec(next, window, cx));
        self.sync_sign_in(window, cx);
        cx.notify();
    }

    /// The card for an agent that has to sign in before its first message.
    fn sync_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let needed = self
            .model
            .read(cx)
            .store
            .new_thread_agent()
            .filter(|agent| agent.auth.state == AuthState::Required)
            .map(|agent| agent.id.clone());
        match needed {
            None => self.sign_in = None,
            Some(id) if self.sign_in.as_ref().is_some_and(|(a, _)| *a == id) => {}
            Some(id) => {
                let agent = id.clone();
                let view =
                    cx.new(|cx| SignIn::new(self.model.clone(), agent, Size::Small, window, cx));
                self.sign_in = Some((id, view));
            }
        }
    }

    fn select_folder(&mut self, next: Option<String>, cx: &mut Context<Self>) {
        let from = self.project.clone();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.retarget_new_draft(from.as_deref(), next.as_deref());
                let agent = match store.composing() {
                    Some(Route::New { agent, .. }) => agent.clone(),
                    _ => None,
                };
                store.navigate(
                    Route::New {
                        project: next,
                        agent,
                    },
                    true,
                );
            })
        });
    }

    fn agent_picker(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let current = store.new_thread_agent().cloned();
        let entries: Vec<(String, String, String, bool)> = store
            .picker_agents()
            .into_iter()
            .map(|a| {
                let detail = if let Some(error) = &a.error {
                    error.clone()
                } else if !a.installed {
                    store.tr("composer.unavailable").into()
                } else if a.auth.state == AuthState::Required {
                    store.tr("composer.needsSignIn").into()
                } else if let Some(provider) = &a.auth.provider {
                    let via = store.trv("settings.via", &[("provider", provider)]);
                    match &a.auth.endpoint {
                        Some(endpoint) => format!("{via} · {endpoint}"),
                        None => via,
                    }
                } else {
                    a.auth.account.clone().unwrap_or_default()
                };
                let name = format!(
                    "{} {}",
                    a.name,
                    a.version.as_deref().map(short_version).unwrap_or_default()
                );
                // A long failure reads as one line.
                let detail = detail.split_whitespace().collect::<Vec<_>>().join(" ");
                (a.id.clone(), name, detail, a.installed && a.error.is_none())
            })
            .collect();
        let refresh = store.tr("settings.refreshAgents");
        let manage = store.tr("composer.manageAgents");
        let prepare = store.tr("composer.refreshOptions");
        let detecting = store.tr(if store.agents_loading {
            "composer.detectingAgents"
        } else {
            "composer.noAgentsFound"
        });
        let can_prepare = store.can_prepare_options();
        let refreshing = store.agents_loading;
        let label = current
            .as_ref()
            .map_or_else(|| store.tr("composer.agent").to_owned(), |a| a.name.clone());
        let icon = current
            .as_ref()
            .map(|a| widgets::agent_icon(&a.id, 14., cx));
        let model = self.model.clone();
        Button::new("agent-picker")
            .accessibility_label(label.clone())
            .on_click(|_, _, _| {})
            .ghost()
            .small()
            .dropdown_caret(true)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(6.))
                    .children(icon)
                    .child(label),
            )
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.min_w(px(260.)).scrollable(true).max_h(px(420.));
                if entries.is_empty() {
                    menu = menu.label(detecting);
                }
                for (id, name, detail, usable) in &entries {
                    let model = model.clone();
                    let id = id.clone();
                    let spoken = format!("{name} {detail}");
                    let (agent_id, name, detail) = (id.clone(), name.clone(), detail.clone());
                    menu = menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            div()
                                .flex()
                                .items_center()
                                .gap(dp(8.))
                                .child(widgets::agent_icon(&agent_id, 14., cx))
                                .child(div().child(name.clone()))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::color(cx, "mutedForeground"))
                                        .child(detail.clone()),
                                )
                        })
                        .accessibility_label(spoken)
                        .disabled(!usable)
                        .on_click(move |_, _, cx| {
                            let id = id.clone();
                            model.update(cx, |model, cx| {
                                model.act(cx, |store| store.choose_agent(&id))
                            });
                        }),
                    );
                }
                menu = menu.separator();
                if can_prepare {
                    let model = model.clone();
                    menu = menu.item(
                        PopupMenuItem::new(prepare)
                            .icon(widgets::lucide("sliders-horizontal"))
                            .on_click(move |_, _, cx| {
                                model.update(cx, |model, cx| {
                                    model.act(cx, |store| store.prepare_options())
                                });
                            }),
                    );
                }
                let refresh_model = model.clone();
                menu = menu.item(
                    PopupMenuItem::new(refresh)
                        .icon(widgets::lucide("refresh-cw"))
                        .disabled(refreshing)
                        .on_click(move |_, _, cx| {
                            refresh_model.update(cx, |model, cx| {
                                model.act(cx, |store| store.fetch_agents(true))
                            });
                        }),
                );
                let manage_model = model.clone();
                menu.item(
                    PopupMenuItem::new(manage)
                        .icon(widgets::lucide("settings"))
                        .on_click(move |_, _, cx| {
                            manage_model.update(cx, |model, cx| {
                                model.act(cx, |store| {
                                    store.navigate(Route::Settings(SettingsSection::Agents), false)
                                })
                            });
                        }),
                )
            })
            .into_any_element()
    }

    fn toggle_projects(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !open {
            self.projects = None;
            return cx.notify();
        }
        let (entity, adder, model) = (cx.weak_entity(), cx.weak_entity(), self.model.clone());
        let shared = self.model.clone();
        let menu = cx.new(|cx| {
            ProjectMenu::new(
                shared,
                move |path, _, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.projects = None;
                        this.select_folder(path, cx);
                        cx.notify();
                    });
                },
                move |window, cx| {
                    let _ = adder.update(cx, |this, cx| {
                        this.projects = None;
                        cx.notify();
                    });
                    dialogs::add_project(model.clone(), window, cx)
                },
                window,
                cx,
            )
        });
        let focus = menu.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        self.projects = Some(menu);
        cx.notify();
    }

    fn project_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let home = store
            .app
            .as_ref()
            .map(|a| a.home_dir.clone())
            .unwrap_or_default();
        let current = store.new_thread_cwd();
        let label = current.as_ref().map_or_else(
            || store.tr("composer.quickChat").to_owned(),
            |_| store.new_thread_folder_name().unwrap_or_default(),
        );
        let place = current
            .as_deref()
            .and_then(|cwd| project_place(&store.projects, cwd));
        let title = store.tr("composer.project");
        let missing = store.missing_folder();
        let muted = theme::color(cx, "mutedForeground");
        let icon = match &current {
            None => widgets::icon("message-square", 14., muted).into_any_element(),
            Some(_) if missing => widgets::icon("folder-x", 14., muted).into_any_element(),
            Some(_) => widgets::monogram(&label, place.as_deref(), cx)
                .size(dp(14.))
                .into_any_element(),
        };
        // The path only from 640px up.
        let path = current
            .as_ref()
            .filter(|_| window.viewport_size().width >= px(640.))
            .map(|cwd| tilde_path(cwd, &home));
        let weak = cx.weak_entity();
        let menu = self.projects.clone();
        Popover::new("project-menu")
            .anchor(Anchor::BottomLeft)
            .p_0()
            .trigger(
                Button::new("project-picker")
                    .accessibility_label(label.clone())
                    .on_click(|_, _, _| {})
                    .ghost()
                    .small()
                    .tooltip(title)
                    .dropdown_caret(true)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(dp(6.))
                            .child(icon)
                            .child(div().max_w(dp(192.)).truncate().child(label))
                            .children(path.map(|path| {
                                div()
                                    .max_w(dp(192.))
                                    .truncate()
                                    .font_family(rows::mono(cx))
                                    .text_xs()
                                    .text_color(muted.opacity(0.7))
                                    .child(path)
                            })),
                    ),
            )
            .open(menu.is_some())
            .on_open_change(move |open, window, cx| {
                let _ = weak.update(cx, |this, cx| this.toggle_projects(*open, window, cx));
            })
            .when_some(menu, |p, menu| {
                let focus = menu.read(cx).focus_handle(cx);
                p.track_focus(&focus).content(move |_, _, _| menu.clone())
            })
            .into_any_element()
    }
    fn worktree_picker(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = &self.model.read(cx).store;
        let cwd = store.new_thread_cwd()?;
        let result = store.worktrees.get(&cwd).or_else(|| {
            store.worktrees.values().find(|r| {
                r.worktrees
                    .iter()
                    .any(|w| path_key(&w.path) == path_key(&cwd))
            })
        })?;
        let worktrees: Vec<_> = result
            .worktrees
            .iter()
            .filter(|w| w.exists)
            .cloned()
            .collect();
        if worktrees.len() < 2 {
            return None;
        }
        let branch_of = |w: &verre_proto::rpc::WorktreeInfo| {
            w.branch.clone().unwrap_or_else(|| {
                w.head
                    .as_deref()
                    .map(|h| h.chars().take(7).collect())
                    .unwrap_or_else(|| verre_client::format::basename(&w.path).to_owned())
            })
        };
        let current = worktrees
            .iter()
            .find(|w| path_key(&w.path) == path_key(&cwd))
            .map(branch_of)
            .unwrap_or_default();
        let labels = (
            store.tr("worktree.main"),
            store.tr("worktree.detached"),
            store.tr("worktree.badge"),
        );
        let entity = cx.entity();
        let home = store
            .app
            .as_ref()
            .map(|a| a.home_dir.clone())
            .unwrap_or_default();
        Some(
            Button::new("worktree-picker")
                .on_click(|_, _, _| {})
                .ghost()
                .small()
                .dropdown_caret(true)
                .icon(widgets::lucide("git-branch"))
                .label(current)
                .dropdown_menu(move |mut menu, _, _| {
                    for worktree in &worktrees {
                        let marker = if worktree.is_main {
                            labels.0
                        } else if worktree.detached {
                            labels.1
                        } else {
                            labels.2
                        };
                        let entity = entity.clone();
                        let path = worktree.path.clone();
                        let name = format!("{} · {marker}", branch_of(worktree));
                        let shown = tilde_path(&worktree.path, &home);
                        let spoken = format!("{name}. {shown}");
                        menu = menu.item(
                            PopupMenuItem::element(move |_, cx| {
                                let muted = theme::color(cx, "mutedForeground");
                                let path = path_label(&shown, None, cx);
                                div()
                                    .flex()
                                    .flex_col()
                                    .max_w(dp(320.))
                                    .child(div().truncate().child(name.clone()))
                                    .child(path.text_xs().text_color(muted))
                            })
                            .accessibility_label(spoken)
                            .checked(path_key(&worktree.path) == path_key(&cwd))
                            .on_click(move |_, _, cx| {
                                let path = path.clone();
                                entity.update(cx, |this, cx| this.select_folder(Some(path), cx))
                            }),
                        );
                    }
                    menu
                })
                .into_any_element(),
        )
    }
}

impl NewThreadView {
    /// The agent and what became of loading its settings, drawn in the box's toolbar.
    fn leading(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut controls = vec![self.agent_picker(cx)];
        let store = &self.model.read(cx).store;
        let loading = store.new_thread.loading;
        let muted = theme::color(cx, "mutedForeground");
        if loading || store.agents_loading {
            controls.push(widgets::spinner().small().color(muted).into_any_element());
        }
        if let Some(error) = store.new_thread.error.clone().filter(|_| !loading) {
            let model = self.model.clone();
            controls.push(
                Button::new("options-error")
                    .ghost()
                    .small()
                    .h(dp(28.))
                    .text_color(theme::color(cx, "errorForeground"))
                    .icon(widgets::lucide("refresh-cw"))
                    .label(store.tr("composer.optionsFailed"))
                    .tooltip(error)
                    .on_click(move |_, _, cx| {
                        model.update(cx, |model, cx| model.act(cx, |store| store.retry_options()));
                    })
                    .into_any_element(),
            );
        }
        if store.new_thread.needs_session && !loading {
            if store.can_load_options() {
                let model = self.model.clone();
                controls.push(
                    Button::new("load-options")
                        .ghost()
                        .small()
                        .h(dp(28.))
                        .icon(widgets::lucide("sliders-horizontal"))
                        .label(store.tr("composer.loadOptions"))
                        .on_click(move |_, _, cx| {
                            model.update(cx, |model, cx| {
                                model.act(cx, |store| store.prepare_options())
                            });
                        })
                        .into_any_element(),
                );
            } else {
                controls.push(
                    div()
                        .px(dp(6.))
                        .text_xs()
                        .text_color(muted)
                        .child(store.tr("composer.optionsAfterSend"))
                        .into_any_element(),
                );
            }
        }
        if let Some(message) = store.missing_model().filter(|_| !loading) {
            let model = self.model.clone();
            controls.push(
                Button::new("default-model")
                    .ghost()
                    .small()
                    .h(dp(28.))
                    .label(store.tr("composer.useDefaultModel"))
                    .tooltip(message)
                    .on_click(move |_, _, cx| {
                        model.update(cx, |model, cx| {
                            model.act(cx, |store| store.use_default_model())
                        });
                    })
                    .into_any_element(),
            );
        }
        controls
    }
}

impl Render for NewThreadView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let project_picker = self.project_picker(window, cx);
        let worktree_picker = self.worktree_picker(cx);
        let model = self.model.read(cx);
        let store = &model.store;
        let cwd = store.new_thread_cwd();
        let name = store.new_thread_folder_name();
        let missing = store.missing_folder();
        let home = store
            .app
            .as_ref()
            .map(|a| a.home_dir.clone())
            .unwrap_or_default();
        let place = cwd
            .as_deref()
            .and_then(|cwd| project_place(&store.projects, cwd));
        let key = compose_key(cwd.as_deref());
        let outgoing = store.shown_outgoing(&key).cloned();
        let title = store.tr("new.title");
        let muted = theme::color(cx, "mutedForeground");
        let agent_name = store
            .new_thread_agent()
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let heading = match (&cwd, &name) {
            (Some(cwd), Some(name)) => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(dp(4.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(dp(10.))
                        .text_2xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if missing {
                            widgets::icon("folder-x", 28., muted).into_any_element()
                        } else {
                            widgets::monogram(name, place.as_deref(), cx)
                                .size(dp(28.))
                                .text_size(dp(17.))
                                .into_any_element()
                        })
                        .child(div().truncate().child(name.clone())),
                )
                .when(place.is_some(), |d| {
                    d.child(
                        div()
                            .text_xs()
                            .font_family(rows::mono(cx))
                            .text_color(muted.opacity(0.75))
                            .child(tilde_path(cwd, &home)),
                    )
                }),
            _ => div()
                .flex()
                .justify_center()
                .text_2xl()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        };
        // Where the thread will run sits under the box; the agent is picked inside it.
        let status = div()
            .flex()
            .items_center()
            .gap(dp(4.))
            .flex_wrap()
            .px(dp(4.))
            .children(hosts::tag(&self.model.read(cx).store, cx))
            .child(project_picker)
            .children(worktree_picker);
        let chips = store
            .new_thread_agent()
            .and_then(|agent| usage::chips(model, None, &agent.id, cx));
        let status = status.when_some(chips, |d, chips| d.child(div().ml_auto().child(chips)));
        let mut body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .justify_center()
            .px(dp(20.))
            .pb(dp(16.));
        match &outgoing {
            Some(outgoing) => {
                let slow_hint = outgoing
                    .slow(crate::model::now_ms())
                    .then(|| store.trv("composer.startingSlow", &[("agent", &agent_name)]));
                let text = store.trv("composer.starting", &[("agent", &agent_name)]);
                body = body.justify_end().child(rows::column(
                    model,
                    rows::outgoing(
                        outgoing,
                        rows::sent_pictures(
                            &self.model.read(cx).store,
                            &outgoing.draft.attachments,
                        ),
                        text,
                        slow_hint,
                        None::<Div>,
                        cx,
                    ),
                ));
            }
            None => {
                body = body.child(rows::column(
                    model,
                    div().pb(dp(24.)).child(heading).into_any_element(),
                ));
            }
        }
        let card = self
            .sign_in
            .as_ref()
            .map(|(agent, view)| sign_in::card(&self.model, agent, view.clone(), cx));
        let store = &self.model.read(cx).store;
        let turned_off = store.no_agents_enabled().then(|| {
            let model = self.model.clone();
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(dp(8.))
                .px(dp(16.))
                .py(dp(12.))
                .rounded(dp(12.))
                .border_1()
                .border_color(theme::color(cx, "border"))
                .bg(theme::color(cx, "card"))
                .text_sm()
                .child(store.tr("new.noAgentsEnabled"))
                .child(
                    Button::new("open-agent-settings")
                        .outline()
                        .small()
                        .label(store.tr("new.openAgentSettings"))
                        .on_click(move |_, _, cx| {
                            model.update(cx, |model, cx| {
                                model.act(cx, |store| {
                                    let section = SettingsSection::Agents;
                                    store.navigate(Route::Settings(section), false)
                                })
                            });
                        }),
                )
        });
        body = body.child(rows::column(
            model,
            div()
                .flex()
                .flex_col()
                .gap(dp(8.))
                .children(turned_off)
                .children(card)
                .child(self.composer.clone())
                .child(status)
                .into_any_element(),
        ));
        // Over the page rather than above it, so the content centres in the whole window as on
        // the web.
        let pane = model.store.pane_of_new();
        let (start, end) = chrome::insets(model, pane, window);
        let top = chrome::drag_region(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(dp(48.))
                .flex()
                .items_center()
                .justify_end()
                .pl(dp(8. + start))
                .pr(dp(8. + end)),
        )
        .children(chrome::pane_start(&self.model, pane, cx).map(|button| button.mr_auto()))
        .children(pane.map(|pane| chrome::close_pane(&self.model, pane, cx)));
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(body)
            .child(top)
    }
}

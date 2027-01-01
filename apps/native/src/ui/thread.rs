//! One conversation: header, timeline, pending requests and the message box.

use gpui_kit::component::{
    Selectable as _, Sizable as _, Size,
    button::{Button, ButtonVariants as _},
    input::{Escape, Input, InputEvent, InputState},
    live_region::LiveRegion,
    menu::{DropdownMenu as _, PopupMenuItem},
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    RequestError,
    composer::recorded_label,
    format::{project_label, source_label, tilde_path},
    keyboard::Command,
    sidebar::is_quick_chat_folder,
    store::{AgentGone, RightDrawer, Route, SendKind, Status, Store},
    thread_state::is_busy,
    timeline::{changed_count, edited_files, end_label, last_end},
    updates,
};
use verre_proto::{ConfigCategory, ThreadSource, ThreadStatus, ThreadSummary, rpc::OpenTarget};

use super::keys;
use super::widgets::dp;
use super::{
    actions as app_actions, chrome,
    composer::{Composer, Spec},
    requests::RequestDock,
    rows,
    sign_in::{self, SignIn, SignedIn},
    timeline::{TimelineEvent, TimelineView},
    usage,
    voice::VoiceControl,
    widgets,
};
use crate::{model::Model, theme};

const MAX_AUTO_RETRIES: u8 = 2;

pub struct ThreadView {
    model: Entity<Model>,
    pub thread_id: String,
    pub timeline: Entity<TimelineView>,
    requests: Entity<RequestDock>,
    composer: Entity<Composer>,
    idle_seen: bool,
    /// Where the last turn had ended when the one running or run last here began.
    began_after: BeganAfter,
    sign_in: Option<(Entity<SignIn>, Subscription)>,
    /// Automatic reopens after the connection dropped while loading.
    retries: u8,
    /// The title being edited in the header.
    renaming: Option<(Entity<InputState>, Subscription)>,
    /// The press on the changes button came from the other pane: it asks for these changes, also
    /// while the drawer is open.
    changes_turned_to: bool,
    _observe: Subscription,
    _quotes: Subscription,
}

/// What the header's tooltip says about where the thread runs.
#[derive(Clone)]
struct Place {
    agent: String,
    model: Option<String>,
    branch: Option<String>,
    worktree: Option<&'static str>,
    main_root: Option<String>,
    cwd: Option<String>,
    source: Option<String>,
}

impl Place {
    fn lines(&self, cx: &App) -> Div {
        let muted = theme::color(cx, "mutedForeground");
        let row = || div().flex().items_center().gap(dp(4.)).text_color(muted);
        div()
            .flex()
            .flex_col()
            .gap(dp(2.))
            .max_w(dp(384.))
            .text_xs()
            .child(
                div()
                    .flex()
                    .gap(dp(6.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.agent.clone())
                    .children(
                        self.model
                            .as_ref()
                            .map(|model| div().text_color(muted).child(format!("· {model}"))),
                    ),
            )
            .children(self.branch.as_ref().map(|branch| {
                row()
                    .child(widgets::icon("git-branch", 12., muted))
                    .child(div().font_family(rows::mono(cx)).child(branch.clone()))
                    .children(self.worktree.map(|badge| format!("· {badge}")))
            }))
            .children(self.main_root.as_ref().map(|root| {
                row()
                    .child(widgets::icon("folder-git-2", 12., muted))
                    .child(root.clone())
            }))
            .children(self.cwd.as_ref().map(|cwd| {
                div()
                    .font_family(rows::mono(cx))
                    .text_color(muted)
                    .child(cwd.clone())
            }))
            .children(
                self.source
                    .as_ref()
                    .map(|source| div().text_color(muted).child(source.clone())),
            )
    }
}

/// What the composer of this thread writes to.
fn spec(model: &Model, thread_id: &str) -> Spec {
    let store = &model.store;
    let summary = store
        .threads
        .get(thread_id)
        .or_else(|| store.open.get(thread_id).map(|o| &o.summary));
    let open = store.open.get(thread_id);
    let agent_id = summary.map(|s| s.agent_id.clone()).unwrap_or_default();
    let agent = store.agents.iter().find(|a| a.id == agent_id);
    let mut commands = open.map(|o| o.commands.clone()).unwrap_or_default();
    if store.can_ask_side(thread_id) && !commands.iter().any(|c| c.name == "btw") {
        commands.push(verre_proto::SlashCommand {
            native: None,
            leaves_thread: None,
            name: "btw".into(),
            description: Some(store.tr("side.command").into()),
            input_hint: None,
        });
    }
    let read_only = summary.is_some_and(|s| !s.resumable);
    let gone = store.agent_gone(&agent_id).filter(|_| !read_only);
    Spec {
        key: thread_id.to_owned(),
        kind: SendKind::Thread,
        thread: Some(thread_id.to_owned()),
        cwd: summary.and_then(|s| s.cwd.clone()),
        agent_name: agent.map_or_else(|| agent_id.clone(), |a| a.name.clone()),
        options: open.map(|o| o.options.clone()).unwrap_or_default(),
        commands,
        // A send that needs a sign-in fails and brings up the card instead.
        defaults: Default::default(),
        blocked: gone.map(|gone| gone_text(store, gone, agent_name(store, &agent_id))),
        read_only,
        agent_id,
    }
}

pub(super) fn agent_name<'a>(store: &'a Store, id: &'a str) -> &'a str {
    let agent = store.agents.iter().find(|agent| agent.id == id);
    agent.map_or(id, |agent| agent.name.as_str())
}

#[derive(Default)]
struct BeganAfter {
    busy: bool,
    /// None before a turn ran here.
    ordinal: Option<Option<u64>>,
}

/// Tells a screen reader what others see: the turn has ended. Drawn nowhere.
fn said_end(store: &Store, id: &str, began: &mut BeganAfter) -> LiveRegion {
    let mut said = String::new();
    if let Some(thread) = store.open.get(id) {
        let last = last_end(&thread.items);
        let busy = is_busy(thread.summary.status);
        if busy && !began.busy {
            began.ordinal = Some(last.map(|(at, _)| at));
        }
        began.busy = busy;
        // Undoing turns leaves an earlier one last, which is no news.
        if let (Some((at, reason)), Some(after)) = (last, began.ordinal)
            && !busy
            && after.is_none_or(|after| at > after)
        {
            let who = agent_name(store, &thread.summary.agent_id);
            let text = store.tr(end_label(reason));
            said = store.trv("item.said", &[("who", who), ("text", text)]);
        }
    }
    LiveRegion::new(ElementId::Name(format!("turn-ended:{id}").into()), said)
        .absolute()
        .size_0()
        .overflow_hidden()
}

fn gone_text(store: &Store, gone: AgentGone, agent: &str) -> String {
    match gone {
        AgentGone::TurnedOff => store.trv("thread.agentOff", &[("agent", agent)]),
        AgentGone::Removed => store.tr("thread.agentGone").to_owned(),
    }
}

impl ThreadView {
    pub fn new(
        model: Entity<Model>,
        thread_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let id = thread_id.clone();
        model.update(cx, |model, cx| model.act(cx, |store| store.retain(&id)));
        let timeline =
            cx.new(|cx| TimelineView::new(model.clone(), thread_id.clone(), true, window, cx));
        let requests = cx.new(|cx| RequestDock::new(model.clone(), thread_id.clone(), cx));
        let initial = spec(model.read(cx), &thread_id);
        let composer = cx.new(|cx| Composer::new(model.clone(), initial, window, cx));
        let observe = cx.observe_in(&model, window, |this, _, window, cx| {
            let next = spec(this.model.read(cx), &this.thread_id);
            this.composer
                .update(cx, |composer, cx| composer.set_spec(next, window, cx));
            this.refresh_git(cx);
            this.sync_load(window, cx);
            cx.notify();
        });
        let quotes = cx.subscribe_in(&timeline, window, |this, _, event, window, cx| {
            let TimelineEvent::Quote(block) = event;
            this.composer
                .update(cx, |composer, cx| composer.insert_block(block, window, cx));
        });
        cx.on_release(|this, cx| {
            let id = this.thread_id.clone();
            this.model
                .update(cx, |model, cx| model.act(cx, |store| store.release(&id)));
        })
        .detach();
        let mut this = Self {
            model,
            thread_id,
            timeline,
            requests,
            composer,
            idle_seen: false,
            began_after: BeganAfter::default(),
            sign_in: None,
            retries: 0,
            renaming: None,
            changes_turned_to: false,
            _observe: observe,
            _quotes: quotes,
        };
        this.refresh_git(cx);
        this.sync_load(window, cx);
        this.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
        this
    }

    fn agent_id(&self, cx: &App) -> String {
        self.summary(cx).map_or_else(
            || {
                let id = self.thread_id.split(':').next();
                id.unwrap_or_default().to_owned()
            },
            |summary| summary.agent_id,
        )
    }

    /// The sign-in card and the retries of a thread that did not load.
    fn sync_load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let agent_id = self.agent_id(cx);
        let store = &self.model.read(cx).store;
        let open = store.open.contains_key(&self.thread_id);
        if open {
            self.retries = 0;
        }
        let failure = store.open_errors.get(&self.thread_id).filter(|_| !open);
        let asked = failure.is_some_and(|error| error.needs_sign_in())
            || (open
                && (store.sign_in_required.contains(&self.thread_id)
                    || store.agents.iter().any(|a| {
                        a.id == agent_id && a.auth.state == verre_proto::AuthState::Required
                    })));
        let known = store.agents.iter().any(|a| a.id == agent_id);
        let dropped = failure.is_some_and(|error| error.is_disconnected())
            && store.connection == Status::Open;
        if !(asked && known) {
            self.sign_in = None;
        } else if self.sign_in.is_none() {
            let view =
                cx.new(|cx| SignIn::new(self.model.clone(), agent_id, Size::Small, window, cx));
            let done = cx.subscribe(&view, |this, _, _: &SignedIn, cx| {
                let id = this.thread_id.clone();
                this.model
                    .update(cx, |model, cx| model.act(cx, |store| store.signed_in(&id)));
            });
            self.sign_in = Some((view, done));
        }
        if dropped && self.retries < MAX_AUTO_RETRIES {
            self.retries += 1;
            let id = self.thread_id.clone();
            let last = self.retries == MAX_AUTO_RETRIES;
            self.model.update(cx, |model, cx| {
                model.act(cx, |store| {
                    store.open_thread(&id, true);
                    if last {
                        store.clear_resumed_thread(&id);
                    }
                })
            });
        }
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        self.retries = 0;
        let id = self.thread_id.clone();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| store.open_thread(&id, false))
        });
    }

    fn sign_in_card(&self, cx: &App) -> Option<AnyElement> {
        let (view, _) = self.sign_in.as_ref()?;
        let agent_id = self.agent_id(cx);
        Some(sign_in::card(&self.model, &agent_id, view.clone(), cx))
    }

    /// Why the thread cannot go on, with the switch that lets it where there is one.
    fn agent_gone(&self, cx: &App) -> Option<AnyElement> {
        let store = &self.model.read(cx).store;
        let summary = self.summary(cx).filter(|summary| summary.resumable)?;
        let gone = store.agent_gone(&summary.agent_id)?;
        let text = gone_text(store, gone, agent_name(store, &summary.agent_id));
        let turn_on = (gone == AgentGone::TurnedOff && updates::manages(store.app.as_ref()))
            .then(|| store.tr("thread.agentTurnOn"));
        let model = self.model.clone();
        let patch = serde_json::json!({ "agents": { summary.agent_id: { "enabled": true } } });
        Some(
            div()
                .flex()
                .items_center()
                .gap(dp(12.))
                .px(dp(12.))
                .py(dp(8.))
                .rounded(dp(12.))
                .border_1()
                .border_color(theme::color(cx, "border"))
                .bg(theme::color(cx, "muted").opacity(0.4))
                .text_sm()
                .text_color(theme::color(cx, "mutedForeground"))
                .child(div().flex_1().min_w_0().child(text))
                .children(turn_on.map(|label| {
                    Button::new("turn-agent-on")
                        .small()
                        .label(label)
                        .on_click(move |_, _, cx| {
                            let patch = patch.clone();
                            model.update(cx, |model, cx| {
                                model.act(cx, |store| store.update_settings(patch, |_, _| {}))
                            });
                        })
                }))
                .into_any_element(),
        )
    }

    /// Why the thread is not here, with the way out.
    fn load_failure(&self, error: &RequestError, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let muted = theme::color(cx, "mutedForeground");
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(dp(12.))
            .px(dp(20.))
            .text_sm()
            .text_color(muted)
            .text_center();
        if error.needs_sign_in()
            && let Some(card) = self.sign_in_card(cx)
        {
            return body
                .child(rows::column(self.model.read(cx), card))
                .into_any_element();
        }
        let exhausted = error.is_disconnected() && self.retries >= MAX_AUTO_RETRIES;
        if error.is_disconnected() && !exhausted {
            return body
                .flex_row()
                .gap(dp(8.))
                .child(widgets::spinner().small())
                .child(store.tr("thread.reconnecting"))
                .into_any_element();
        }
        let message = store.tr(if exhausted {
            "thread.loadDisconnected"
        } else {
            "thread.notFound"
        });
        let (again, back) = (store.tr("common.retry"), store.tr("thread.backToList"));
        let model = self.model.clone();
        body.child(div().max_w(dp(448.)).child(message))
            .when(!error.is_disconnected(), |d| {
                d.child(div().max_w(dp(512.)).text_xs().child(error.message.clone()))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(dp(8.))
                    .child(
                        Button::new("retry-load")
                            .outline()
                            .small()
                            .label(again)
                            .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                    )
                    .child(
                        Button::new("back-to-list")
                            .ghost()
                            .small()
                            .label(back)
                            .on_click(move |_, _, cx| {
                                model.update(cx, |model, cx| {
                                    model.act(cx, |store| store.navigate(Route::Empty, true))
                                });
                            }),
                    ),
            )
            .into_any_element()
    }

    /// Before the thread is known there is nothing to name yet.
    fn bare_header(&self, loading: bool, window: &Window, cx: &App) -> AnyElement {
        let model = self.model.read(cx);
        let pane = model.store.pane_of(&self.thread_id);
        let (start, end) = chrome::insets(model, pane, window);
        let pl = if pane.is_some() { 14. } else { 20. } + start;
        let pr = if end > 0. { end } else { 20. };
        chrome::drag_region(
            div()
                .h(dp(48.))
                .flex_none()
                .flex()
                .items_center()
                .gap(dp(8.))
                .pl(dp(pl))
                .pr(dp(pr)),
        )
        .children(chrome::pane_start(&self.model, pane, cx))
        .when(loading, |d| {
            d.child(
                widgets::spinner()
                    .small()
                    .color(theme::color(cx, "mutedForeground")),
            )
        })
        .children(pane.map(|pane| {
            div()
                .flex_1()
                .flex()
                .justify_end()
                .child(chrome::close_pane(&self.model, pane, cx))
        }))
        .into_any_element()
    }

    /// Git status and worktrees refresh whenever a project thread becomes idle.
    fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let model = self.model.read(cx);
        let Some(summary) = model.store.threads.get(&self.thread_id) else {
            return;
        };
        let idle = matches!(summary.status, ThreadStatus::Idle | ThreadStatus::Error);
        if idle == self.idle_seen {
            return;
        }
        self.idle_seen = idle;
        let Some(cwd) = summary.cwd.clone().filter(|_| idle) else {
            return;
        };
        if is_quick_chat_folder(&cwd, &model.store.projects, model.store.app.as_ref()) {
            return;
        }
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.refresh_git_status(&cwd);
                store.refresh_worktrees(&cwd);
            })
        });
    }

    pub fn voice(&self, cx: &App) -> Option<Entity<VoiceControl>> {
        self.composer.read(cx).voice()
    }

    pub fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
    }

    fn summary(&self, cx: &App) -> Option<ThreadSummary> {
        let store = &self.model.read(cx).store;
        store
            .threads
            .get(&self.thread_id)
            .or_else(|| store.open.get(&self.thread_id).map(|o| &o.summary))
            .cloned()
    }

    fn header(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let model = self.model.read(cx);
        let store = &model.store;
        let Some(summary) = self.summary(cx) else {
            let loading = !store.open_errors.contains_key(&self.thread_id);
            return self.bare_header(loading, window, cx);
        };
        let agent = store.agents.iter().find(|a| a.id == summary.agent_id);
        let home = store
            .app
            .as_ref()
            .map(|a| a.home_dir.clone())
            .unwrap_or_default();
        let cwd = summary.cwd.clone().filter(|c| !c.trim().is_empty());
        let quick = cwd
            .as_deref()
            .is_some_and(|c| is_quick_chat_folder(c, &store.projects, store.app.as_ref()));
        let worktrees = cwd
            .as_deref()
            .filter(|_| !quick)
            .and_then(|c| store.worktrees.get(c))
            .filter(|w| w.is_repo);
        let worktree = worktrees.and_then(|w| {
            w.worktrees
                .iter()
                .find(|tree| tree.is_current && !tree.is_main)
        });
        let main_root = worktree.and(worktrees).and_then(|w| w.main_root.as_deref());
        let project_label = cwd.as_deref().map(|cwd| {
            if quick {
                store.tr("sidebar.quickChats").to_owned()
            } else {
                project_label(&store.projects, main_root.unwrap_or(cwd))
            }
        });
        let branch = cwd
            .as_deref()
            .filter(|_| !quick)
            .and_then(|c| store.git_status.get(c))
            .and_then(|s| s.branch.clone());
        let locale = store.language();
        let option = store.open.get(&self.thread_id).and_then(|open| {
            open.options
                .iter()
                .find(|option| option.category == ConfigCategory::Model)
        });
        let chosen = option
            .map(|option| option.current_value.as_str())
            .filter(|value| !value.is_empty())
            .or(summary.model.as_deref())
            .map(|value| recorded_label(option, value, locale));
        let main_root = main_root
            .map(|root| store.trv("worktree.mainRepo", &[("path", &tilde_path(root, &home))]));
        let source = (summary.source != ThreadSource::Verre).then(|| {
            let source = source_label(
                summary.source,
                summary.origin.as_deref(),
                &summary.agent_id,
                agent.map(|a| a.name.as_str()),
                locale,
            );
            store.trv("thread.from", &[("source", &source)])
        });
        let tree_branch = worktree.and(branch.clone());
        let place = Place {
            agent: agent.map_or_else(|| summary.agent_id.clone(), |a| a.name.clone()),
            model: chosen,
            branch,
            worktree: worktree.map(|_| store.tr("worktree.badge")),
            main_root,
            cwd: cwd.as_deref().map(|c| tilde_path(c, &home)),
            source: source.clone(),
        };
        let footer = (source, place.cwd.clone());
        let pane = store.pane_of(&self.thread_id);
        let muted = theme::color(cx, "mutedForeground");
        let attaching = store.attaching.contains(&self.thread_id);
        let parent = summary
            .parent
            .as_ref()
            .and_then(|p| store.threads.get(&p.thread_id).cloned());
        let parent_id = summary.parent.as_ref().map(|p| p.thread_id.clone());
        let read_only_hint = store.trv(
            "thread.readOnlyHint",
            &[("agent", &agent.map_or_else(String::new, |a| a.name.clone()))],
        );
        let read_only = store.tr("thread.readOnly");
        let archived = store.tr("sidebar.archived");
        let parent_label = store.tr("thread.parent");
        let chevron = || widgets::icon("chevron-right", 14., muted.opacity(0.45)).flex_none();
        let split = pane.is_some();
        let mut left = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(dp(6.))
            .text_sm();
        left = left.child(
            div()
                .id("where")
                .tooltip(move |window, cx| {
                    let place = place.clone();
                    Tooltip::element(move |_, cx| place.lines(cx)).build(window, cx)
                })
                .min_w_0()
                .flex()
                .flex_shrink(2.)
                .items_center()
                .gap(dp(6.))
                .text_color(muted)
                .child(widgets::agent_icon(&summary.agent_id, 14., cx))
                .when(attaching, |d| {
                    d.child(div().flex_none().child(widgets::spinner().xsmall()))
                })
                .when(!attaching && summary.live, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .size(dp(6.))
                            .rounded_full()
                            .bg(theme::color(cx, "success")),
                    )
                })
                .when_some(project_label.clone(), |d, label| {
                    d.child(
                        div()
                            .min_w_0()
                            .max_w(dp(if split { 84. } else { 144. }))
                            .truncate()
                            .child(label),
                    )
                })
                // A worktree is a branch of its project; its folder is in the tooltip.
                .when_some(if split { None } else { tree_branch }, |d, branch| {
                    d.child(div().flex_none().child("·"))
                        .child(div().min_w_0().max_w(dp(120.)).truncate().child(branch))
                }),
        );
        if project_label.is_some() {
            left = left.child(chevron());
        }
        if let Some(parent_id) = parent_id {
            let model = self.model.clone();
            let label = parent
                .as_ref()
                .map_or_else(|| parent_label.to_owned(), |p| p.label().to_owned());
            left = left
                .child(
                    div()
                        .id("parent-link")
                        .min_w_0()
                        .flex()
                        .flex_shrink(2.)
                        .items_center()
                        .gap(dp(4.))
                        .max_w(dp(176.))
                        .text_color(muted)
                        .cursor_pointer()
                        .child(match &parent {
                            Some(parent) => widgets::agent_icon(&parent.agent_id, 14., cx),
                            None => widgets::icon("corner-left-up", 14., muted).into_any_element(),
                        })
                        .child(div().min_w_0().truncate().child(label))
                        .on_click(move |_, _, cx| {
                            app_actions::navigate(&model, Route::Thread(parent_id.clone()), cx)
                        }),
                )
                .child(chevron());
        }
        let title = match &self.renaming {
            Some((input, _)) => div()
                .flex_1()
                .min_w_0()
                .max_w(dp(448.))
                .occlude()
                .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                    cx.stop_propagation();
                    this.renaming = None;
                    cx.notify();
                }))
                .child(Input::new(input).small())
                .into_any_element(),
            None => {
                let title = summary.label().to_owned();
                div()
                    .id("title")
                    .min_w_0()
                    .truncate()
                    .occlude()
                    .font_weight(FontWeight::MEDIUM)
                    // Of two threads side by side, the one in use has its title in full colour.
                    .when(pane.is_some_and(|pane| !pane.in_use), |d| {
                        d.text_color(muted)
                    })
                    .child(title.clone())
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if event.click_count() == 2 {
                            this.start_rename(title.clone(), window, cx);
                        }
                    }))
                    .into_any_element()
            }
        };
        // The title takes what is left, so the project name before it is not cut short.
        left = left.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(dp(6.))
                .child(title)
                .when(summary.pinned, |d| {
                    d.child(widgets::icon("pin", 12., muted.opacity(0.7)))
                })
                .children(self.source_link(&summary, cx)),
        );

        let mut right = div().flex_none().flex().items_center().gap(dp(4.));
        if !summary.resumable {
            right = right.child(widgets::with_tooltip(
                badge("lock", read_only, "warningForeground", cx).id("read-only"),
                read_only_hint,
            ));
        }
        if summary.archived {
            right = right.child(badge("archive", archived, "mutedForeground", cx));
        }
        right = right.children(self.side_pill(cx));
        right = right.children(self.children_pill(&summary, cx));
        right = right.children(self.changes_pill(cwd.as_deref(), split, cx));
        if store_is_local(self.model.read(cx)) {
            let term_cwd = cwd.clone().unwrap_or_default();
            let term_model = self.model.clone();
            let term_open = matches!(
                self.model.read(cx).store.right_drawer,
                Some(RightDrawer::Terminal { .. })
            );
            right = right.child(
                widgets::icon_button("thread-terminal", "square-terminal", "Terminal", cx)
                    .selected(term_open)
                    .on_click(move |_, _, cx| {
                        let cwd = term_cwd.clone();
                        term_model.update(cx, |model, cx| {
                            model.act(cx, |store| {
                                if matches!(store.right_drawer, Some(RightDrawer::Terminal { .. }))
                                {
                                    store.close_drawer();
                                } else {
                                    store.open_drawer(RightDrawer::Terminal { cwd });
                                }
                            });
                        });
                    }),
            );
            right = right.child(
                widgets::icon_button("thread-browser", "globe", "Browser", cx).on_click(
                    move |_, _, cx| {
                        open_browser_app("https://google.com", cx);
                    },
                ),
            );
        }
        if let Some(cwd) = cwd.clone().filter(|_| store_is_local(self.model.read(cx))) {
            right = right.child(self.open_menu(cwd, cx));
        }
        let menu_model = self.model.clone();
        let menu_id = self.thread_id.clone();
        let more = self.model.read(cx).store.tr("thread.more");
        let (source, path) = footer;
        right = right.child(
            widgets::invocable(widgets::icon_button("thread-more", "ellipsis", more, cx))
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                    let mut menu =
                        app_actions::thread_menu(menu, menu_model.clone(), &menu_id, window, cx);
                    // Where the session comes from and lives, under the actions.
                    if source.is_some() || path.is_some() {
                        menu = menu.separator();
                    }
                    if let Some(source) = source.clone() {
                        menu = menu.label(source);
                    }
                    if let Some(path) = path.clone() {
                        menu = menu.item(
                            PopupMenuItem::element(move |_, cx| {
                                div()
                                    .max_w(dp(240.))
                                    .py(dp(4.))
                                    .whitespace_normal()
                                    .font_family(super::rows::mono(cx))
                                    .text_size(dp(11.))
                                    .text_color(theme::color(cx, "mutedForeground"))
                                    .child(path.clone())
                            })
                            .disabled(true),
                        );
                    }
                    menu
                }),
        );

        right = right.children(pane.map(|pane| chrome::close_pane(&self.model, pane, cx)));
        let model = self.model.read(cx);
        let (start, end) = chrome::insets(model, pane, window);
        let pl = if split { 14. } else { 20. } + start;
        let pr = if end > 0. { end } else { 20. };
        chrome::drag_region(
            div()
                .h(dp(48.))
                .flex_none()
                .flex()
                .items_center()
                .gap(dp(8.))
                .pl(dp(pl))
                .pr(dp(pr)),
        )
        .children(chrome::pane_start(&self.model, pane, cx))
        .child(left)
        .child(right.occlude())
        .into_any_element()
    }

    /// On a branch, the way back to the thread it was made from.
    fn source_link(&self, summary: &ThreadSummary, cx: &Context<Self>) -> Option<AnyElement> {
        let fork = summary.forked_from.as_ref()?;
        let store = &self.model.read(cx).store;
        let source = store.threads.get(&fork.thread_id);
        let title = source.map_or(fork.title.as_str(), |source| source.label());
        let label = SharedString::from(store.trv("thread.forkedFrom", &[("title", title)]));
        let muted = theme::color(cx, "mutedForeground");
        let foreground = theme::color(cx, "foreground");
        let (model, id) = (self.model.clone(), fork.thread_id.clone());
        let link = div()
            .id("fork-source")
            .role(Role::Link)
            .aria_label(label.clone())
            .tab_index(0)
            .flex()
            .flex_shrink(2.)
            .min_w(dp(16.))
            .items_center()
            .gap(dp(4.))
            .max_w(dp(224.))
            .occlude()
            .text_xs()
            .text_color(muted)
            .cursor_pointer()
            .hover(move |style| style.text_color(foreground))
            .child(widgets::icon("git-fork", 12., muted))
            .child(div().min_w_0().truncate().child(label.clone()))
            .on_click(move |_, _, cx| app_actions::navigate(&model, Route::Thread(id.clone()), cx));
        Some(widgets::with_tooltip(link, label).into_any_element())
    }

    fn start_rename(&mut self, title: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(title.clone()));
        let events = cx.subscribe_in(&input, window, move |this, input, event, _, cx| {
            if !matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                return;
            }
            // Only the first of these counts.
            if this.renaming.take().is_none() {
                return;
            }
            let value = input.read(cx).value().trim().to_string();
            if !value.is_empty() && value != title {
                let id = this.thread_id.clone();
                this.model.update(cx, |model, cx| {
                    model.act(cx, |store| {
                        store.update_thread(&id, serde_json::json!({ "title": value }), |_, _| {})
                    })
                });
            }
            cx.notify();
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.renaming = Some((input, events));
        cx.notify();
    }

    fn side_pill(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = &self.model.read(cx).store;
        let answered = store
            .open
            .get(&self.thread_id)
            .map_or(0, |o| o.side_answers.len());
        let asked = store.side_questions.get(&self.thread_id);
        let pending = asked.is_some_and(|q| q.iter().any(|q| q.error.is_none()));
        let count = answered + asked.map_or(0, Vec::len);
        (count > 0).then(|| {
            self.pill(
                "side",
                "message-circle-question-mark",
                count.to_string(),
                pending,
                RightDrawer::Side,
                cx,
            )
        })
    }

    fn children_pill(
        &mut self,
        summary: &ThreadSummary,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let store = &self.model.read(cx).store;
        let known: Vec<&ThreadSummary> = store
            .threads
            .values()
            .filter(|t| {
                t.parent
                    .as_ref()
                    .is_some_and(|p| p.thread_id == self.thread_id)
            })
            .collect();
        let count = (summary.child_count as usize).max(known.len());
        if count == 0 {
            return None;
        }
        let busy = known
            .iter()
            .any(|t| verre_client::thread_state::is_busy(t.status));
        let drawer = match (count, known.first()) {
            (1, Some(only)) => RightDrawer::Child {
                thread: only.id.clone(),
                from_parent: Some(self.thread_id.clone()),
            },
            _ => RightDrawer::Children {
                parent: self.thread_id.clone(),
            },
        };
        Some(self.pill("children", "workflow", count.to_string(), busy, drawer, cx))
    }

    fn changes_pill(
        &mut self,
        cwd: Option<&str>,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let store = &self.model.read(cx).store;
        let status = cwd.and_then(|c| store.git_status.get(c));
        let in_use = store.route.thread() == Some(self.thread_id.as_str());
        let open = in_use && store.right_drawer == Some(RightDrawer::Changes);
        let (count, added, removed) = match status.filter(|s| s.is_repo && s.dirty) {
            Some(status) => (
                changed_count(status) as usize,
                status
                    .files
                    .iter()
                    .filter_map(|f| f.additions)
                    .map(u64::from)
                    .sum(),
                status
                    .files
                    .iter()
                    .filter_map(|f| f.deletions)
                    .map(u64::from)
                    .sum(),
            ),
            None => {
                let edited = store
                    .open
                    .get(&self.thread_id)
                    .map(|thread| edited_files(&thread.items))?;
                let added = edited.iter().map(|f| f.added).sum();
                let removed = edited.iter().map(|f| f.removed).sum();
                (edited.len(), added, removed)
            }
        };
        if count == 0 {
            return None;
        }
        let conflicts = status
            .is_some_and(|status| status.files.iter().any(|file| file.status == "conflicted"));
        let mut label = store.trv("changes.pill", &[("n", &count.to_string())]);
        if conflicts {
            label = format!("{label} · {}", store.tr("changes.status.conflicted"));
        }
        let label = keys::hint(self.model.read(cx), &label, Command::Changes);
        let tone = theme::color(
            cx,
            if conflicts {
                "errorForeground"
            } else {
                "mutedForeground"
            },
        );
        let button = Button::new("changes")
            .ghost()
            .small()
            .selected(open)
            .tooltip(label)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(6.))
                    .text_xs()
                    .text_color(tone)
                    .child(widgets::icon("file-diff", 14., tone))
                    .child(count.to_string())
                    .when(!compact && added + removed > 0, |d| {
                        d.child(rows::diff_counts(added, removed, cx))
                    }),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                let turned_to = std::mem::take(&mut this.changes_turned_to);
                this.model.update(cx, |model, cx| {
                    model.act(cx, |store| {
                        if turned_to {
                            store.open_drawer(RightDrawer::Changes);
                        } else {
                            store.toggle_drawer(RightDrawer::Changes);
                        }
                    })
                });
            }));
        Some(
            div()
                .capture_any_mouse_down(cx.listener(move |this, _, _, _| {
                    this.changes_turned_to = !in_use;
                }))
                .child(button)
                .into_any_element(),
        )
    }

    fn pill(
        &self,
        id: &'static str,
        icon: &str,
        label: String,
        busy: bool,
        drawer: RightDrawer,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let model = self.model.clone();
        let muted = theme::color(cx, "mutedForeground");
        // The list stays pressed while one of its sessions is peeked at, and closes it too.
        let open = match (&drawer, &self.model.read(cx).store.right_drawer) {
            (RightDrawer::Side, Some(RightDrawer::Side)) => true,
            (RightDrawer::Side, _) => false,
            (_, Some(RightDrawer::Children { parent })) => *parent == self.thread_id,
            (_, Some(RightDrawer::Child { from_parent, .. })) => {
                from_parent.as_ref() == Some(&self.thread_id)
            }
            _ => false,
        };
        Button::new(id)
            .ghost()
            .small()
            .selected(open)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(4.))
                    .text_xs()
                    .map(|d| {
                        if busy {
                            d.child(
                                widgets::spinner()
                                    .xsmall()
                                    .color(theme::color(cx, "infoForeground")),
                            )
                        } else {
                            d.child(widgets::icon(icon, 14., muted))
                        }
                    })
                    .child(label),
            )
            .on_click(move |_, _, cx| {
                let drawer = drawer.clone();
                model.update(cx, |model, cx| {
                    model.act(cx, |store| {
                        if open {
                            store.close_drawer()
                        } else {
                            store.open_drawer(drawer)
                        }
                    })
                });
            })
            .into_any_element()
    }

    fn open_menu(&mut self, cwd: String, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let title = store.tr("open.editor");
        let items = [
            (store.tr("open.editor"), "code", OpenTarget::Editor),
            (
                store.tr("open.terminal"),
                "square-terminal",
                OpenTarget::Terminal,
            ),
            (store.tr("open.folder"), "folder-open", OpenTarget::Folder),
        ];
        let model = self.model.clone();
        widgets::invocable(widgets::icon_button(
            "open-external",
            "square-arrow-out-up-right",
            title,
            cx,
        ))
        .dropdown_menu(move |mut menu, _, _| {
            for (label, icon, target) in items {
                let (model, cwd) = (model.clone(), cwd.clone());
                menu = menu.item(
                    PopupMenuItem::new(label)
                        .icon(widgets::lucide(icon))
                        .on_click(move |_, _, cx| {
                            model.update(cx, |model, cx| {
                                model.act(cx, |store| store.open_external(&cwd, target))
                            });
                        }),
                );
            }
            menu
        })
        .into_any_element()
    }
}

fn store_is_local(model: &Model) -> bool {
    model.store.host.is_none()
}

fn open_browser_app(url: &str, cx: &mut App) {
    #[cfg(target_os = "windows")]
    {
        let edge_paths = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ];
        if let Some(edge) = edge_paths.into_iter().find(|p| std::path::Path::new(p).is_file()) {
            let _ = std::process::Command::new(edge)
                .arg(format!("--app={url}"))
                .arg("--window-size=960,720")
                .spawn();
            return;
        }
    }
    cx.open_url(url);
}

fn badge(icon: &str, label: &str, role: &str, cx: &App) -> Div {
    let color = theme::color(cx, role);
    div()
        .flex()
        .items_center()
        .gap(dp(4.))
        .px(dp(6.))
        .py(dp(2.))
        .rounded(dp(6.))
        .border_1()
        .border_color(color.opacity(0.4))
        .text_xs()
        .text_color(color)
        .child(widgets::icon(icon, 12., color))
        .child(label.to_owned())
}

impl ThreadView {
    /// Stays under the composer while the thread allows by itself; a click turns it off.
    fn auto_allow_badge(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let store = &self.model.read(cx).store;
        store
            .open
            .get(&self.thread_id)
            .filter(|open| open.summary.auto_allow)?;
        let (on, off) = (store.tr("autoAllow.on"), store.tr("autoAllow.off"));
        let color = theme::color(cx, "warningForeground");
        let surface = theme::color(cx, "warningSurface");
        let (model, id) = (self.model.clone(), self.thread_id.clone());
        let badge = div()
            .id("auto-allow")
            .role(Role::Button)
            .aria_label(SharedString::from(format!("{on}. {off}")))
            .tab_index(0)
            .h(dp(24.))
            .min_w_0()
            .flex()
            .items_center()
            .gap(dp(6.))
            .px(dp(8.))
            .rounded_full()
            .bg(surface.opacity(0.4))
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .cursor_pointer()
            .hover(|s| s.bg(surface))
            .focus_visible(|s| s.bg(surface))
            .child(widgets::icon("shield-off", 14., color))
            .child(div().min_w_0().truncate().child(on))
            .child(widgets::icon("x", 12., color))
            .on_click(move |_, _, cx| {
                app_actions::update_thread(&model, &id, serde_json::json!({"autoAllow": false}), cx)
            });
        Some(widgets::with_tooltip(badge, off))
    }

    fn composer_status(&self, cx: &App) -> Option<Div> {
        let badge = self.auto_allow_badge(cx);
        let chips = usage::chips(
            self.model.read(cx),
            Some(&self.thread_id),
            &self.agent_id(cx),
            cx,
        );
        if badge.is_none() && chips.is_none() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(dp(12.))
                .gap_y(dp(4.))
                .px(dp(4.))
                .children(badge)
                .when_some(chips, |row, chips| {
                    row.child(div().ml_auto().min_w_0().child(chips))
                }),
        )
    }
}

impl Render for ThreadView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = self.header(window, cx);
        let store = &self.model.read(cx).store;
        let failure = store
            .open_errors
            .get(&self.thread_id)
            .filter(|_| !store.open.contains_key(&self.thread_id))
            .cloned();
        if let Some(error) = failure {
            let body = self.load_failure(&error, cx);
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(header)
                .child(body);
        }
        let gone = self.agent_gone(cx);
        let card = self.sign_in_card(cx).filter(|_| gone.is_none());
        let store = &self.model.read(cx).store;
        let ended = said_end(store, &self.thread_id, &mut self.began_after);
        let model = self.model.read(cx);
        let dock = rows::column(
            model,
            div()
                .flex()
                .flex_col()
                .gap(dp(8.))
                .pb(dp(12.))
                .child(ended)
                .child(self.requests.clone())
                .children(card)
                .children(gone)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(dp(6.))
                        .child(self.composer.clone())
                        .children(self.composer_status(cx)),
                )
                .into_any_element(),
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(div().flex_1().min_h_0().child(self.timeline.clone()))
            .child(div().flex_none().child(dock))
    }
}

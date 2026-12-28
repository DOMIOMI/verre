//! One conversation: header, timeline, pending requests and the message box.

use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenuItem},
    spinner::Spinner,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    format::{basename, path_key, tilde_path},
    sidebar::is_quick_chat_folder,
    store::{RightDrawer, Route, SendKind},
};
use verre_proto::{ThreadStatus, ThreadSummary, rpc::OpenTarget};

use super::widgets::dp;
use super::{
    actions as app_actions, chrome,
    composer::{Composer, Spec},
    dialogs,
    requests::RequestDock,
    rows,
    timeline::{TimelineEvent, TimelineView},
    widgets,
};
use crate::{model::Model, theme};

pub struct ThreadView {
    model: Entity<Model>,
    pub thread_id: String,
    pub timeline: Entity<TimelineView>,
    requests: Entity<RequestDock>,
    composer: Entity<Composer>,
    idle_seen: bool,
    _observe: Subscription,
    _quotes: Subscription,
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
    let blocked = match agent {
        Some(agent) if agent.auth.state == verre_proto::AuthState::Required => {
            Some(store.tr("composer.needsSignIn").to_owned())
        }
        Some(agent) if !agent.installed => Some(store.tr("composer.unavailable").to_owned()),
        _ => None,
    };
    Spec {
        key: thread_id.to_owned(),
        kind: SendKind::Thread,
        thread: Some(thread_id.to_owned()),
        cwd: summary.and_then(|s| s.cwd.clone()),
        agent_name: agent.map_or_else(|| agent_id.clone(), |a| a.name.clone()),
        agent_id,
        options: open.map(|o| o.options.clone()).unwrap_or_default(),
        commands,
        blocked,
        read_only,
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
            _observe: observe,
            _quotes: quotes,
        };
        this.refresh_git(cx);
        this.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
        this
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
            return div().h(dp(48.)).into_any_element();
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
        let project_label = cwd.as_deref().map(|cwd| {
            if quick {
                store.tr("sidebar.quickChats").to_owned()
            } else {
                store
                    .projects
                    .iter()
                    .find(|p| path_key(&p.path) == path_key(cwd))
                    .map_or_else(|| basename(cwd).to_owned(), |p| p.name.clone())
            }
        });
        let branch = cwd
            .as_deref()
            .filter(|_| !quick)
            .and_then(|c| store.git_status.get(c))
            .and_then(|s| s.branch.clone());
        let tooltip = [
            agent.map(|a| a.name.clone()),
            summary.model.clone(),
            branch,
            cwd.as_deref().map(|c| tilde_path(c, &home)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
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
        let chevron = || widgets::icon("chevron-right", 14., muted.opacity(0.45));
        let mut left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(dp(6.))
            .text_sm();
        left = left.child(widgets::with_tooltip(
            div()
                .id("where")
                .flex()
                .items_center()
                .gap(dp(6.))
                .min_w_0()
                .text_color(muted)
                .child(widgets::agent_icon(&summary.agent_id, 14., cx))
                .when(attaching, |d| d.child(Spinner::new().xsmall()))
                .when(!attaching && summary.live, |d| {
                    d.child(
                        div()
                            .size(dp(6.))
                            .rounded_full()
                            .bg(theme::color(cx, "success")),
                    )
                })
                .when_some(project_label.clone(), |d, label| {
                    d.child(div().max_w(dp(144.)).truncate().child(label))
                }),
            tooltip,
        ));
        if project_label.is_some() {
            left = left.child(chevron());
        }
        if let Some(parent_id) = parent_id {
            let model = self.model.clone();
            let label = parent
                .as_ref()
                .map_or_else(|| parent_label.to_owned(), |p| p.title.clone());
            left = left
                .child(
                    div()
                        .id("parent-link")
                        .flex()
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
        let rename_model = self.model.clone();
        let rename_id = self.thread_id.clone();
        left = left.child(
            div()
                .id("title")
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(summary.title.clone())
                .on_click(move |event: &ClickEvent, window, cx| {
                    if event.click_count() == 2 {
                        dialogs::rename(rename_model.clone(), &rename_id, window, cx);
                    }
                }),
        );
        if summary.pinned {
            left = left.child(widgets::icon("pin", 12., muted.opacity(0.7)));
        }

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
        right = right.children(self.changes_pill(cwd.as_deref(), cx));
        if let Some(cwd) = cwd.clone().filter(|_| store_is_local(self.model.read(cx))) {
            right = right.child(self.open_menu(cwd, cx));
        }
        let menu_model = self.model.clone();
        let menu_id = self.thread_id.clone();
        let more = self.model.read(cx).store.tr("thread.more");
        right = right.child(
            widgets::icon_button("thread-more", "ellipsis", more).dropdown_menu(
                move |menu, _, cx| app_actions::thread_menu(menu, menu_model.clone(), &menu_id, cx),
            ),
        );

        let model = self.model.read(cx);
        let start = chrome::start_inset(model, window);
        let end = chrome::end_inset(chrome::Slot::Main, model);
        chrome::drag_region(
            div()
                .h(dp(48.))
                .flex_none()
                .flex()
                .items_center()
                .gap(dp(8.))
                .pl(dp(20. + start))
                .pr(dp(20. + end)),
        )
        .children(chrome::expand_button(&self.model, cx))
        .child(left)
        .child(right.occlude())
        .into_any_element()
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

    fn changes_pill(&mut self, cwd: Option<&str>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = &self.model.read(cx).store;
        let status = cwd.and_then(|c| store.git_status.get(c));
        let (count, added, removed) = match status.filter(|s| s.is_repo && s.dirty) {
            Some(status) => (
                status.files.len(),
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
                    .map(|thread| super::drawer::edited_files(&thread.items))?;
                let added = edited.iter().map(|f| f.added).sum();
                let removed = edited.iter().map(|f| f.removed).sum();
                (edited.len(), added, removed)
            }
        };
        if count == 0 {
            return None;
        }
        let label = store.tr("changes.pill");
        let model = self.model.clone();
        Some(
            Button::new("changes")
                .ghost()
                .small()
                .tooltip(label)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(dp(6.))
                        .text_xs()
                        .child(widgets::icon(
                            "file-diff",
                            14.,
                            theme::color(cx, "mutedForeground"),
                        ))
                        .child(count.to_string())
                        .when(added + removed > 0, |d| {
                            d.child(rows::diff_counts(added, removed, cx))
                        }),
                )
                .on_click(move |_, _, cx| {
                    model.update(cx, |model, cx| {
                        model.act(cx, |store| store.toggle_drawer(RightDrawer::Changes))
                    });
                })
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
        Button::new(id)
            .ghost()
            .small()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(4.))
                    .text_xs()
                    .map(|d| {
                        if busy {
                            d.child(Spinner::new().xsmall())
                        } else {
                            d.child(widgets::icon(icon, 14., muted))
                        }
                    })
                    .child(label),
            )
            .on_click(move |_, _, cx| {
                let drawer = drawer.clone();
                model.update(cx, |model, cx| {
                    model.act(cx, |store| store.toggle_drawer(drawer))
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
        widgets::icon_button("open-external", "square-arrow-out-up-right", title)
            .dropdown_menu(move |mut menu, _, _| {
                for (label, icon, target) in items {
                    let (model, cwd) = (model.clone(), cwd.clone());
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .icon(widgets::lucide(icon))
                            .on_click(move |_, _, cx| {
                                model.update(cx, |model, cx| {
                                    model.act(cx, |store| {
                                        store.open_external(&cwd, target, None, None)
                                    })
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

impl Render for ThreadView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = self.header(window, cx);
        let model = self.model.read(cx);
        let dock = rows::column(
            model,
            div()
                .flex()
                .flex_col()
                .gap(dp(8.))
                .pb(dp(12.))
                .child(self.requests.clone())
                .child(self.composer.clone())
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

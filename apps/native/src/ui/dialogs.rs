//! Rename, delete, project and confirmation dialogs.

use gpui_kit::component::{
    Disableable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::Dialog,
    input::{Input, InputEvent, InputState},
};
use gpui_kit::*;
use tokio::sync::oneshot;
use verre_client::{store::Route, updates};
use verre_proto::ThreadSummary;

use super::{folders, widgets::dp};
use crate::{model::Model, theme};

/// The web's dialog, 20px inside and 16px corners, with its buttons in `footer`.
pub fn frame(dialog: Dialog) -> Dialog {
    dialog.p(dp(20.)).pb_0().rounded(dp(16.))
}

/// The bar across the bottom of a dialog; it has to be the last thing in the dialog.
pub fn footer(cx: &App) -> Div {
    div()
        .flex()
        .justify_end()
        .gap(dp(8.))
        .mx(dp(-20.))
        .px(dp(20.))
        .py(dp(16.))
        .rounded_b(dp(15.))
        .border_t_1()
        .border_color(theme::color(cx, "border"))
        .bg(theme::color(cx, "muted").opacity(0.72))
        .text_color(theme::color(cx, "foreground"))
}

/// Title, explanation and two buttons; the confirm button runs `confirm`.
#[allow(clippy::too_many_arguments)]
pub fn confirm(
    title: String,
    description: String,
    cancel: &'static str,
    action: &'static str,
    destructive: bool,
    window: &mut Window,
    cx: &mut App,
    confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    confirm_closing(
        title,
        description,
        cancel,
        action,
        destructive,
        window,
        cx,
        confirm,
        |_| {},
    )
}

/// `confirm`, also running `closed` however the dialog goes away.
#[allow(clippy::too_many_arguments)]
pub fn confirm_closing(
    title: String,
    description: String,
    cancel: &'static str,
    action: &'static str,
    destructive: bool,
    window: &mut Window,
    cx: &mut App,
    confirm: impl Fn(&mut Window, &mut App) + 'static,
    closed: impl Fn(&mut App) + 'static,
) {
    let confirm = std::rc::Rc::new(confirm);
    let closed = std::rc::Rc::new(closed);
    window.open_dialog(cx, move |dialog, _, cx| {
        let confirm = confirm.clone();
        let closed = closed.clone();
        let muted = theme::color(cx, "mutedForeground");
        // Closing from a button does not run `on_close`, so the buttons run `closed` themselves.
        let done = closed.clone();
        let button = Button::new("confirm")
            .label(action)
            .on_click(move |_, window, cx| {
                window.close_dialog(cx);
                confirm(window, cx);
                done(cx);
            });
        let button = if destructive {
            button.danger()
        } else {
            button.primary()
        };
        let cancelled = closed.clone();
        frame(dialog)
            .title(title.clone())
            .w(px(448.))
            .on_close(move |_, _, cx| closed(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(dp(16.))
                    .child(
                        div()
                            .id("confirm-text")
                            .role(Role::Label)
                            .aria_value(SharedString::from(description.clone()))
                            .text_sm()
                            .text_color(muted)
                            .child(description.clone()),
                    )
                    .child(
                        footer(cx)
                            .child(Button::new("cancel").ghost().label(cancel).on_click(
                                move |_, window, cx| {
                                    window.close_dialog(cx);
                                    cancelled(cx);
                                },
                            ))
                            .child(button),
                    ),
            )
    });
}

fn summary(model: &Entity<Model>, id: &str, cx: &App) -> Option<ThreadSummary> {
    let store = &model.read(cx).store;
    store
        .threads
        .get(id)
        .or_else(|| store.open.get(id).map(|o| &o.summary))
        .cloned()
}

pub fn rename(model: Entity<Model>, id: &str, window: &mut Window, cx: &mut App) {
    let Some(thread) = summary(&model, id, cx) else {
        return;
    };
    let id = id.to_owned();
    let store = &model.read(cx).store;
    let agent = store.agents.iter().find(|a| a.id == thread.agent_id);
    let native = agent.is_some_and(|a| a.capabilities.session_management.rename);
    let name = agent.map_or(thread.agent_id.as_str(), |a| a.name.as_str());
    let (title, hint, cancel, save) = (
        store.tr("thread.rename"),
        store.trv(
            if native {
                "thread.renameNative"
            } else {
                "thread.renameLocal"
            },
            &[("agent", name)],
        ),
        store.tr("common.cancel"),
        store.tr("common.save"),
    );
    let input = cx.new(|cx| InputState::new(window, cx).default_value(thread.label().to_owned()));
    let commit = {
        let model = model.clone();
        let input = input.clone();
        let old = thread.label().to_owned();
        std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
            let value = input.read(cx).value().trim().to_string();
            window.close_dialog(cx);
            if value.is_empty() || value == old {
                return;
            }
            let id = id.clone();
            model.update(cx, |model, cx| {
                model.act(cx, |store| {
                    store.update_thread(&id, serde_json::json!({ "title": value }), |_, _| {})
                })
            });
        })
    };
    let subscription = {
        let commit = commit.clone();
        window.subscribe(&input, cx, move |_, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                commit(window, cx);
            }
        })
    };
    let subscription = std::rc::Rc::new(subscription);
    input.update(cx, |input, cx| input.focus(window, cx));
    window.open_dialog(cx, move |dialog, _, cx| {
        let commit = commit.clone();
        let _keep = subscription.clone();
        frame(dialog).title(title).w(px(448.)).child(
            div()
                .flex()
                .flex_col()
                .gap(dp(12.))
                .child(Input::new(&input))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::color(cx, "mutedForeground"))
                        .child(hint.clone()),
                )
                .child(
                    footer(cx)
                        .mt(dp(4.))
                        .child(
                            Button::new("cancel")
                                .ghost()
                                .label(cancel)
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("save")
                                .primary()
                                .label(save)
                                .on_click(move |_, window, cx| commit(window, cx)),
                        ),
                ),
        )
    });
}

/// Asks before a session is deleted through its agent. Nothing can be confirmed until the list
/// of linked sessions it takes along has arrived.
struct DeleteDialog {
    model: Entity<Model>,
    thread: ThreadSummary,
    /// Ids of the linked sessions deleted along with it.
    children: Option<Vec<String>>,
    error: Option<String>,
    deleting: bool,
}

impl DeleteDialog {
    fn preview(&mut self, cx: &mut Context<Self>) {
        self.children = None;
        self.error = None;
        let id = self.thread.id.clone();
        let receiver = self.model.update(cx, |model, cx| {
            model.ask::<Vec<String>>(
                cx,
                "threads.deletePreview",
                serde_json::json!({ "threadId": id }),
            )
        });
        cx.spawn(async move |this, cx| {
            let result = receiver.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok(ids)) => this.children = Some(ids),
                    Ok(Err(error)) => this.error = Some(error.message),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ids) = self.children.clone() else {
            return;
        };
        self.deleting = true;
        let id = self.thread.id.clone();
        let (sender, receiver) = oneshot::channel();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.delete_thread(&id, ids, move |store, ok| {
                    if ok {
                        let message = store.tr("thread.deleted");
                        store.toast_success(message);
                    }
                    let _ = sender.send(ok);
                })
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let ok = receiver.await.unwrap_or(false);
            let _ = this.update_in(cx, |this, window, cx| {
                this.deleting = false;
                if ok {
                    window.close_dialog(cx);
                } else {
                    // What would be deleted may have changed.
                    this.preview(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for DeleteDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = &self.model.read(cx).store;
        let agent = store
            .agents
            .iter()
            .find(|a| a.id == self.thread.agent_id)
            .map_or_else(|| self.thread.agent_id.clone(), |a| a.name.clone());
        let body = store.trv("thread.deleteBody", &[("agent", &agent)]);
        let cancel = store.tr("common.cancel");
        let retry = store.tr("common.retry");
        let action = store.tr(if self.children.is_some() {
            "thread.deleteConfirm"
        } else {
            "common.loading"
        });
        let children = self.children.as_ref().filter(|c| !c.is_empty()).map(|c| {
            let count = c.len().to_string();
            store.trv("thread.deleteChildren", &[("count", &count)])
        });
        let muted = theme::color(cx, "mutedForeground");
        let line = |text: String| div().child(text);
        let buttons = footer(cx)
            .child(
                Button::new("cancel-delete")
                    .ghost()
                    .label(cancel)
                    .disabled(self.deleting)
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .child(match self.error {
                Some(_) => Button::new("retry-delete")
                    .primary()
                    .label(retry)
                    .on_click(cx.listener(|this, _, _, cx| this.preview(cx))),
                None => Button::new("confirm-delete")
                    .danger()
                    .label(action)
                    .disabled(self.deleting || self.children.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx))),
            });
        div()
            .flex()
            .flex_col()
            .gap(dp(8.))
            .text_sm()
            .text_color(muted)
            .child(line(format!("“{}”", self.thread.label())))
            .child(line(body))
            .children(children.map(line))
            .children(self.error.clone().map(line))
            .child(buttons.mt(dp(8.)))
    }
}

pub fn delete(model: Entity<Model>, id: &str, window: &mut Window, cx: &mut App) {
    let Some(thread) = summary(&model, id, cx) else {
        return;
    };
    let title = model.read(cx).store.tr("thread.deleteTitle");
    let view = cx.new(|cx| {
        let mut view = DeleteDialog {
            model,
            thread,
            children: None,
            error: None,
            deleting: false,
        };
        view.preview(cx);
        view
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        // It stays until the agent has answered.
        let closable = !view.read(cx).deleting;
        frame(dialog)
            .title(title)
            .w(px(448.))
            .keyboard(closable)
            .overlay_closable(closable)
            .close_button(closable)
            .child(view.clone())
    });
}
pub fn add_project(model: Entity<Model>, window: &mut Window, cx: &mut App) {
    let store = &model.read(cx).store;
    if !updates::manages(store.app.as_ref()) {
        let message = store.tr("remote.addFolderLocal");
        model.update(cx, |model, cx| {
            model.act(cx, |store| store.toast_info(message))
        });
        return;
    }
    folders::browse(model.clone(), window, cx, move |path, cx| {
        model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.add_project(&path, |store, result| match result {
                    Ok(project) => {
                        store.set_project_expanded(&project.path, true);
                        store.navigate(
                            Route::New {
                                project: Some(project.path),
                                agent: None,
                            },
                            false,
                        );
                    }
                    Err(error) => store.toast_error(error.message),
                })
            })
        });
    });
}

/// Says what allowing by itself means before turning it on for a thread.
pub fn auto_allow(model: Entity<Model>, id: &str, window: &mut Window, cx: &mut App) {
    let store = &model.read(cx).store;
    let description = [
        store.tr("autoAllow.body"),
        store.tr("autoAllow.exceptions"),
        store.tr("autoAllow.ends"),
    ]
    .join("\n\n");
    let (title, cancel, action) = (
        store.tr("autoAllow.title").to_owned(),
        store.tr("common.cancel"),
        store.tr("autoAllow.confirm"),
    );
    let id = id.to_owned();
    confirm(
        title,
        description,
        cancel,
        action,
        true,
        window,
        cx,
        move |_, cx| {
            super::actions::update_thread(&model, &id, serde_json::json!({"autoAllow": true}), cx)
        },
    );
}

pub fn archive_project(
    model: Entity<Model>,
    path: &str,
    name: &str,
    archivable: usize,
    window: &mut Window,
    cx: &mut App,
) {
    let store = &model.read(cx).store;
    let title = store.trv("sidebar.archiveProjectTitle", &[("name", name)]);
    let mut description = store.tr("sidebar.archiveProjectDescription").to_owned();
    if archivable > 0 {
        let count = store.trv(
            "sidebar.archiveProjectCount",
            &[("count", &archivable.to_string())],
        );
        description = format!("{count} {description}");
    }
    let (cancel, action) = (store.tr("common.cancel"), store.tr("thread.archive"));
    let path = path.to_owned();
    confirm(
        title,
        description,
        cancel,
        action,
        false,
        window,
        cx,
        move |_, cx| {
            let path = path.clone();
            model.update(cx, |model, cx| {
                model.act(cx, |store| store.archive_project(&path, None))
            });
        },
    );
}

pub fn remove_project(
    model: Entity<Model>,
    path: &str,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let path = path.to_owned();
    let name = name.to_owned();
    let (sender, receiver) = oneshot::channel();
    let (target, shown) = (path.clone(), name.clone());
    model.update(cx, |model, cx| {
        model.act(cx, |store| {
            store.remove_project(&target, move |store, removed| {
                if removed {
                    let message = store.trv("sidebar.removed", &[("name", &shown)]);
                    store.toast_success(message);
                }
                let _ = sender.send(removed);
            })
        })
    });
    // Sessions still point at the folder, so it stays; hiding it is what is left.
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        if !matches!(receiver.await, Ok(false)) {
            return;
        }
        let _ = handle.update(cx, |_, window, cx| {
            let store = &model.read(cx).store;
            let (title, description) = (name.clone(), store.tr("sidebar.removeKept").to_owned());
            let (cancel, hide) = (store.tr("common.cancel"), store.tr("sidebar.hideProject"));
            confirm(
                title,
                description,
                cancel,
                hide,
                false,
                window,
                cx,
                move |_, cx| {
                    let path = path.clone();
                    model.update(cx, |model, cx| {
                        model.act(cx, |store| {
                            store.update_project(&path, serde_json::json!({"hidden": true}))
                        })
                    });
                },
            );
        });
    })
    .detach();
}

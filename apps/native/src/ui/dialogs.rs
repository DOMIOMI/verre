//! Rename, delete, project and confirmation dialogs.

use gpui_kit::component::{
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::*;
use verre_client::store::Route;
use verre_proto::ThreadSummary;

use super::widgets::dp;
use crate::{model::Model, theme};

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
        dialog
            .title(title.clone())
            .w(px(420.))
            .on_close(move |_, _, cx| closed(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(dp(16.))
                    .child(div().text_sm().text_color(muted).child(description.clone()))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(dp(8.))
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
    let native = store
        .agents
        .iter()
        .find(|a| a.id == thread.agent_id)
        .is_some_and(|a| a.capabilities.session_management.rename);
    let (title, hint, cancel, save) = (
        store.tr("thread.rename"),
        store.tr(if native {
            "thread.renameNative"
        } else {
            "thread.renameLocal"
        }),
        store.tr("common.cancel"),
        store.tr("common.save"),
    );
    let input = cx.new(|cx| InputState::new(window, cx).default_value(thread.title.clone()));
    let commit = {
        let model = model.clone();
        let input = input.clone();
        let old = thread.title.clone();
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
        dialog.title(title).w(px(420.)).child(
            div()
                .flex()
                .flex_col()
                .gap(dp(12.))
                .child(Input::new(&input))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::color(cx, "mutedForeground"))
                        .child(hint),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(dp(8.))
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

/// Deleting through the agent; linked sessions it also removes are listed first.
pub fn delete(model: Entity<Model>, id: &str, window: &mut Window, cx: &mut App) {
    let Some(thread) = summary(&model, id, cx) else {
        return;
    };
    let id = id.to_owned();
    let receiver = model.update(cx, |model, cx| {
        model.ask::<verre_proto::rpc::ThreadsListResult>(
            cx,
            "threads.deletePreview",
            serde_json::json!({ "threadId": id }),
        )
    });
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let children = receiver.await.ok().and_then(Result::ok).map(|r| r.threads);
        let _ = handle.update(cx, |_, window, cx| {
            show_delete(model, id, thread, children.unwrap_or_default(), window, cx)
        });
    })
    .detach();
}

fn show_delete(
    model: Entity<Model>,
    id: String,
    thread: ThreadSummary,
    children: Vec<ThreadSummary>,
    window: &mut Window,
    cx: &mut App,
) {
    let store = &model.read(cx).store;
    let agent = store
        .agents
        .iter()
        .find(|a| a.id == thread.agent_id)
        .map_or_else(|| thread.agent_id.clone(), |a| a.name.clone());
    let title = store.tr("thread.delete").to_owned();
    let mut description = store.trv(
        "thread.deleteConfirm",
        &[("title", &thread.title), ("agent", &agent)],
    );
    if !children.is_empty() {
        description.push_str("\n\n");
        description.push_str(&store.trv(
            "thread.deleteChildren",
            &[("n", &children.len().to_string())],
        ));
        for child in &children {
            description.push_str("\n• ");
            description.push_str(&child.title);
        }
    }
    let (cancel, action) = (store.tr("common.cancel"), store.tr("thread.delete"));
    let ids: Vec<String> = children.iter().map(|c| c.id.clone()).collect();
    confirm(
        title,
        description,
        cancel,
        action,
        true,
        window,
        cx,
        move |_, cx| {
            let (id, ids) = (id.clone(), ids.clone());
            model.update(cx, |model, cx| {
                model.act(cx, |store| store.delete_thread(&id, ids, |_, _| {}))
            });
        },
    );
}

pub fn add_project(model: Entity<Model>, _: &mut Window, cx: &mut App) {
    let local = model.read(cx).store.host.is_none();
    if !local {
        return;
    }
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: None,
    });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(mut paths))) = receiver.await else {
            return;
        };
        let Some(path) = paths.pop() else {
            return;
        };
        let path = path.to_string_lossy().into_owned();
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
    })
    .detach();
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
                model.act(cx, |store| {
                    store.archive_project_threads(&path, None, |store, result| match result {
                        Ok(result) => {
                            let failed = result.failures.len();
                            if let Some(first) = result.failures.values().next() {
                                let message = store.trv(
                                    "sidebar.archiveFailed",
                                    &[("count", &failed.to_string())],
                                );
                                store.toast_error(format!("{message} {first}"));
                            }
                            if result.archived_count == 0 && failed == 0 {
                                let message = store.tr("sidebar.archiveProjectEmpty");
                                store.toast_info(message);
                            } else if result.archived_count > 0 {
                                let message = store.trv(
                                    "sidebar.archiveProjectDone",
                                    &[("count", &result.archived_count.to_string())],
                                );
                                store.toast_success(message);
                            }
                        }
                        Err(error) => store.toast_error(error.message),
                    })
                })
            });
        },
    );
}

pub fn remove_project(model: Entity<Model>, path: &str, name: &str, _: &mut Window, cx: &mut App) {
    let path = path.to_owned();
    let name = name.to_owned();
    model.update(cx, |model, cx| {
        model.act(cx, |store| {
            store.remove_project(&path, move |store, removed| {
                let message = if removed {
                    store.trv("sidebar.removed", &[("name", &name)])
                } else {
                    store.tr("sidebar.removeKept").to_owned()
                };
                if removed {
                    store.toast_success(message);
                } else {
                    store.toast_info(message);
                }
            })
        })
    });
}

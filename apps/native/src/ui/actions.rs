//! Keyboard actions and the operations menus share.

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::*;
use verre_client::store::{RightDrawer, Route};

use super::{dialogs, export, widgets};
use crate::model::Model;

gpui_kit::actions!(
    verre,
    [
        OpenPalette,
        NewThread,
        ToggleSidebar,
        FocusComposer,
        FindInThread,
        ToggleRawLog,
        ToggleChanges,
        PreviousThread,
        NextThread,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        GoBack,
        GoForward,
        StopTurn,
        CloseDrawer,
        OpenSettings,
        Quit,
    ]
);

#[derive(Clone, PartialEq, serde::Deserialize, gpui_kit::Action)]
#[action(namespace = verre, no_json)]
pub struct JumpToActive(pub usize);

pub fn bind_keys(cx: &mut App) {
    // Bindings keep their keystrokes for the life of the app, so these are leaked once.
    let primary = |key: &str| -> &'static str {
        let modifier = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        Box::leak(format!("{modifier}-{key}").into_boxed_str())
    };
    let mut bindings = vec![
        KeyBinding::new(primary("k"), OpenPalette, Some("Verre")),
        KeyBinding::new(primary("n"), NewThread, Some("Verre")),
        KeyBinding::new(primary("b"), ToggleSidebar, Some("Verre")),
        KeyBinding::new(primary("l"), FocusComposer, Some("Verre")),
        KeyBinding::new(primary("f"), FindInThread, Some("Verre")),
        KeyBinding::new(primary("shift-l"), ToggleRawLog, Some("Verre")),
        KeyBinding::new(primary("shift-d"), ToggleChanges, Some("Verre")),
        KeyBinding::new("alt-up", PreviousThread, Some("Verre")),
        KeyBinding::new("alt-down", NextThread, Some("Verre")),
        KeyBinding::new("alt-left", GoBack, Some("Verre")),
        KeyBinding::new("alt-right", GoForward, Some("Verre")),
        KeyBinding::new(primary("="), ZoomIn, Some("Verre")),
        KeyBinding::new(primary("+"), ZoomIn, Some("Verre")),
        KeyBinding::new(primary("-"), ZoomOut, Some("Verre")),
        KeyBinding::new(primary("0"), ZoomReset, Some("Verre")),
        KeyBinding::new(primary(","), OpenSettings, Some("Verre")),
        KeyBinding::new("escape", StopTurn, Some("Composer")),
        KeyBinding::new("escape", CloseDrawer, Some("Verre")),
    ];
    const JUMPS: [&str; 9] = [
        "alt-1", "alt-2", "alt-3", "alt-4", "alt-5", "alt-6", "alt-7", "alt-8", "alt-9",
    ];
    for (index, key) in JUMPS.into_iter().enumerate() {
        bindings.push(KeyBinding::new(key, JumpToActive(index), Some("Verre")));
    }
    cx.bind_keys(bindings);
}

pub fn navigate(model: &Entity<Model>, route: Route, cx: &mut App) {
    model.update(cx, |model, cx| {
        model.act(cx, |store| store.navigate(route, false))
    });
}

pub fn toggle_sidebar(model: &Entity<Model>, cx: &mut App) {
    model.update(cx, |model, cx| {
        let collapsed = model.store.ui.sidebar_collapsed;
        model.act(cx, |store| {
            store.save_pref("sidebarCollapsed", (!collapsed).into(), false)
        })
    });
}

pub fn copy(model: &Entity<Model>, text: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    model.update(cx, |model, cx| {
        model.act(cx, |store| {
            let copied = store.tr("common.copied");
            store.toast_success(copied);
        })
    });
}

pub fn toggle_archive(model: &Entity<Model>, id: &str, cx: &mut App) {
    let id = id.to_owned();
    model.update(cx, |model, cx| {
        let Some(thread) = model
            .store
            .threads
            .get(&id)
            .or_else(|| model.store.open.get(&id).map(|o| &o.summary))
        else {
            return;
        };
        let archived = !thread.archived;
        let unread = model.store.unread.contains_key(&id);
        model.act(cx, |store| {
            let target = id.clone();
            store.update_thread(
                &id,
                serde_json::json!({ "archived": archived }),
                move |store, ok| {
                    if !ok || !archived {
                        return;
                    }
                    let message = store.tr("thread.archivedToast");
                    store.toast_undo(message, target, unread);
                },
            )
        });
    });
}

/// The thread menu of the sidebar and the header.
pub fn thread_menu(
    menu: PopupMenu,
    model: Entity<Model>,
    id: &str,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let store = &model.read(cx).store;
    let Some(thread) = store
        .threads
        .get(id)
        .or_else(|| store.open.get(id).map(|o| &o.summary))
        .cloned()
    else {
        return menu;
    };
    let agent = store
        .agents
        .iter()
        .find(|a| a.id == thread.agent_id)
        .cloned();
    let unread = store.unread.contains_key(id);
    let busy = verre_client::thread_state::is_busy(thread.status);
    let parent = thread.parent.as_ref().map(|p| p.thread_id.clone());
    let has_items = store.open.get(id).is_some_and(|o| !o.items.is_empty());
    let manages = store
        .app
        .as_ref()
        .is_some_and(|a| !a.remote_client || a.manage_host);
    let tr = |key: &str| store.tr(key);
    let labels = [
        tr("thread.rename"),
        tr(if thread.pinned {
            "thread.unpin"
        } else {
            "thread.pin"
        }),
        tr(if unread {
            "thread.markRead"
        } else {
            "thread.markUnread"
        }),
        tr(if thread.archived {
            "thread.unarchive"
        } else {
            "thread.archive"
        }),
        tr("thread.copyResume"),
        tr("thread.fork"),
        tr("thread.rawLog"),
        tr("thread.openParent"),
        tr("thread.copyMarkdown"),
        tr("thread.exportMarkdown"),
        tr("thread.copyId"),
        tr("open.copyPath"),
        tr("thread.autoDeny"),
        tr(if thread.live {
            "thread.detach"
        } else {
            "thread.attach"
        }),
        tr("thread.delete"),
        tr("sidebar.hideChildren"),
    ];
    let item =
        |label: &str, icon: &str| PopupMenuItem::new(label.to_owned()).icon(widgets::lucide(icon));
    let id = id.to_owned();
    let mut menu = menu.min_w(px(224.));
    {
        let (model, id) = (model.clone(), id.clone());
        menu = menu.item(
            item(labels[0], "pencil")
                .on_click(move |_, window, cx| dialogs::rename(model.clone(), &id, window, cx)),
        );
    }
    {
        let (model, id, pinned) = (model.clone(), id.clone(), thread.pinned);
        menu = menu.item(
            item(labels[1], if pinned { "pin-off" } else { "pin" }).on_click(move |_, _, cx| {
                let id = id.clone();
                model.update(cx, |model, cx| {
                    model.act(cx, |store| {
                        store.update_thread(&id, serde_json::json!({"pinned": !pinned}), |_, _| {})
                    })
                });
            }),
        );
    }
    {
        let (model, id) = (model.clone(), id.clone());
        menu = menu.item(
            item(labels[2], if unread { "check" } else { "circle-dot" }).on_click(
                move |_, _, cx| {
                    let id = id.clone();
                    model.update(cx, |model, cx| {
                        model.act(cx, |store| {
                            if unread {
                                store.clear_unread(&id)
                            } else {
                                store.mark_unread(&id)
                            }
                        })
                    });
                },
            ),
        );
    }
    {
        let (model, id) = (model.clone(), id.clone());
        menu = menu.item(
            item(
                labels[3],
                if thread.archived {
                    "archive-restore"
                } else {
                    "archive"
                },
            )
            .on_click(move |_, _, cx| toggle_archive(&model, &id, cx)),
        );
    }
    if let Some(command) = agent
        .as_ref()
        .and_then(|a| a.capabilities.session_management.resume_command.clone())
    {
        let line = command
            .iter()
            .map(|part| part.replace("{id}", &thread.native_id))
            .collect::<Vec<_>>()
            .join(" ");
        let (model, cwd, live, id) = (model.clone(), thread.cwd.clone(), thread.live, id.clone());
        menu = menu.item(
            item(labels[4], "square-terminal").on_click(move |_, _, cx| {
                let text = match &cwd {
                    Some(cwd) => format!("cd \"{cwd}\" && {line}"),
                    None => line.clone(),
                };
                if live {
                    let (model_after, id) = (model.clone(), id.clone());
                    let text = text.clone();
                    model.update(cx, |model, cx| {
                        model.act(cx, |store| {
                            store.detach(&id, false, move |_, ok| {
                                let _ = (ok, &model_after, &text);
                            })
                        })
                    });
                }
                copy(&model, &text, cx);
            }),
        );
    }
    if agent.as_ref().is_some_and(|a| a.capabilities.fork.whole) && thread.resumable {
        let (model, id) = (model.clone(), id.clone());
        menu = menu.item(
            item(labels[5], "git-fork")
                .disabled(busy)
                .on_click(move |_, _, cx| {
                    let id = id.clone();
                    model.update(cx, |model, cx| {
                        model.act(cx, |store| store.fork_thread(&id, None, None, |_, _| {}))
                    });
                }),
        );
    }
    {
        let (model, id) = (model.clone(), id.clone());
        menu = menu.item(item(labels[6], "scroll-text").on_click(move |_, _, cx| {
            let id = id.clone();
            model.update(cx, |model, cx| {
                model.act(cx, |store| {
                    store.navigate(Route::Thread(id), false);
                    store.open_drawer(RightDrawer::Raw);
                })
            });
        }));
    }
    if let Some(parent) = parent {
        let model = model.clone();
        menu = menu.item(
            item(labels[7], "corner-left-up")
                .on_click(move |_, _, cx| navigate(&model, Route::Thread(parent.clone()), cx)),
        );
    }
    menu = menu.separator();
    if has_items {
        let (model_a, id_a) = (model.clone(), id.clone());
        let (model_b, id_b) = (model.clone(), id.clone());
        menu = menu
            .item(
                item(labels[8], "copy")
                    .on_click(move |_, _, cx| export::copy_markdown(model_a.clone(), &id_a, cx)),
            )
            .item(item(labels[9], "download").on_click(move |_, window, cx| {
                export::save_markdown(model_b.clone(), &id_b, window, cx)
            }))
            .separator();
    }
    {
        let (model, native) = (model.clone(), thread.native_id.clone());
        menu =
            menu.item(item(labels[10], "copy").on_click(move |_, _, cx| copy(&model, &native, cx)));
    }
    if let Some(cwd) = thread.cwd.clone() {
        let model = model.clone();
        menu = menu.item(item(labels[11], "copy").on_click(move |_, _, cx| copy(&model, &cwd, cx)));
    }
    if agent.as_ref().is_some_and(|a| a.capabilities.auto_deny)
        && (thread.live || thread.resumable)
        && !thread.archived
    {
        let (model, id, on) = (model.clone(), id.clone(), thread.auto_deny);
        menu = menu.item(
            PopupMenuItem::new(labels[12])
                .checked(on)
                .on_click(move |_, _, cx| {
                    let id = id.clone();
                    model.update(cx, |model, cx| {
                        model.act(cx, |store| {
                            store.update_thread(
                                &id,
                                serde_json::json!({"autoDeny": !on}),
                                |_, _| {},
                            )
                        })
                    });
                }),
        );
    }
    if thread.live || thread.resumable {
        let (model, id, live) = (model.clone(), id.clone(), thread.live);
        menu = menu.item(
            item(labels[13], if live { "unplug" } else { "plug" }).on_click(move |_, _, cx| {
                let id = id.clone();
                model.update(cx, |model, cx| {
                    model.act(cx, |store| {
                        if live {
                            store.detach(&id, false, |_, _| {})
                        } else {
                            store.attach(&id)
                        }
                    })
                });
            }),
        );
    }
    if manages
        && agent
            .as_ref()
            .is_some_and(|a| a.capabilities.session_management.delete)
    {
        let (model, id) = (model.clone(), id.clone());
        menu = menu.item(
            item(labels[14], "trash")
                .on_click(move |_, window, cx| dialogs::delete(model.clone(), &id, window, cx)),
        );
    }
    menu
}

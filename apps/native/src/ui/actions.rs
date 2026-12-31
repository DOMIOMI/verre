//! Keyboard actions and the operations menus share.

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::*;
use tokio::sync::oneshot;
use verre_client::{
    format::{resume_command, wait},
    store::{RightDrawer, Route},
    thread_state::has_unseen_failure,
    updates,
};
use verre_proto::rpc::OpenTarget;

use super::{dialogs, export, widgets, widgets::dp};
use crate::{model::Model, theme};

// Dispatched by buttons; keys are matched against the saved shortcuts by the shell.
gpui_kit::actions!(verre, [OpenPalette, NewThread]);

/// The wait of a host that has not said its own.
const DEFAULT_AUTO_DENY_SECONDS: u32 = 120;

pub fn update_thread(model: &Entity<Model>, id: &str, patch: serde_json::Value, cx: &mut App) {
    model.update(cx, |model, cx| {
        model.act(cx, |store| store.update_thread(id, patch, |_, _| {}))
    });
}

pub fn navigate(model: &Entity<Model>, route: Route, cx: &mut App) {
    model.update(cx, |model, cx| {
        model.act(cx, |store| store.navigate(route, false))
    });
}

pub fn toggle_sidebar(model: &Entity<Model>, cx: &mut App) {
    model.update(cx, |model, cx| {
        if model.narrow {
            model.sidebar_overlay = !model.sidebar_overlay;
            return cx.notify();
        }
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
        let title = thread.label().to_owned();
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
                    let message = store.trv("thread.archivedToast", &[("title", &title)]);
                    store.toast_undo(message, target, unread);
                },
            )
        });
    });
}

/// Hands the session to its agent's command line: Verre lets go of it first, so only one of them
/// writes it, then a terminal opens in its folder with the command copied.
fn continue_in_terminal(
    model: Entity<Model>,
    live: Option<String>,
    command: String,
    cwd: String,
    cx: &mut App,
) {
    let (sender, receiver) = oneshot::channel();
    match live {
        Some(id) => model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.detach(&id, false, move |_, ok| {
                    let _ = sender.send(ok);
                })
            })
        }),
        None => {
            let _ = sender.send(true);
        }
    }
    cx.spawn(async move |cx| {
        if !receiver.await.unwrap_or(false) {
            return;
        }
        cx.update(|cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(command));
            model.update(cx, |model, cx| {
                model.act(cx, |store| {
                    store.open_external(&cwd, OpenTarget::Terminal);
                    let message = store.tr("thread.resumeCopied");
                    store.toast_info(message);
                })
            });
        });
    })
    .detach();
}

/// The thread menu of the sidebar and the header.
pub fn thread_menu(
    menu: PopupMenu,
    model: Entity<Model>,
    id: &str,
    window: &Window,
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
    let busy = verre_client::thread_state::is_busy(thread.status) || store.forking.contains_key(id);
    let parent = thread.parent.as_ref().map(|p| p.thread_id.clone());
    let manages = updates::manages(store.app.as_ref());
    let tr = |key: &str| store.tr(key);
    let local = store.host.is_none();
    let beside = store.can_open_beside(id).then(|| tr("native.openBeside"));
    let (viewed, folder, terminal) = (
        tr("thread.acknowledgeFailure"),
        tr("open.folder"),
        tr("thread.continueInTerminal"),
    );
    let unsupported = store.trv(
        "thread.deleteUnsupported",
        &[(
            "agent",
            agent.as_ref().map_or(thread.agent_id.as_str(), |a| &a.name),
        )],
    );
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
        tr(if thread.live {
            "thread.detach"
        } else {
            "thread.attach"
        }),
        tr("thread.delete"),
        tr("sidebar.hideChildren"),
    ];
    let raw_label = super::keys::hint(
        model.read(cx),
        labels[6],
        verre_client::keyboard::Command::RawLog,
    );
    let item =
        |label: &str, icon: &str| PopupMenuItem::new(label.to_owned()).icon(widgets::lucide(icon));
    let id = id.to_owned();
    // Past twenty rows a menu scrolls, by itself at half the window's height.
    let tallest = window.viewport_size().height - dp(64.).to_pixels(window.rem_size());
    let mut menu = menu.min_w(px(224.)).max_h(tallest);
    if let Some(failure) = thread
        .unseen_failure_id
        .clone()
        .filter(|_| has_unseen_failure(&thread))
    {
        let (model, id) = (model.clone(), id.clone());
        menu = menu.item(item(viewed, "eye").on_click(move |_, _, cx| {
            model.update(cx, |model, cx| {
                model.act(cx, |store| store.acknowledge_failure(&id, &failure))
            });
        }));
    }
    if let Some(label) = beside {
        let (model, id) = (model.clone(), id.clone());
        menu = menu.item(item(label, "columns-2").on_click(move |_, _, cx| {
            model.update(cx, |model, cx| {
                model.act(cx, |store| store.open_beside(&id))
            });
        }));
    }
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
    if parent.is_none() && !thread.archived {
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
    let resume = agent
        .as_ref()
        .filter(|_| thread.resumable)
        .and_then(|a| a.capabilities.session_management.resume_command.as_deref())
        .and_then(|parts| resume_command(parts, &thread.native_id));
    let cwd = thread.cwd.clone().filter(|cwd| !cwd.trim().is_empty());
    if let Some(cwd) = cwd.clone().filter(|_| local) {
        let (model_a, path) = (model.clone(), cwd.clone());
        menu = menu
            .separator()
            .item(item(folder, "folder-open").on_click(move |_, _, cx| {
                model_a.update(cx, |model, cx| {
                    model.act(cx, |store| store.open_external(&path, OpenTarget::Folder))
                });
            }));
        if let Some(command) = resume.clone() {
            let (model, id, live) = (model.clone(), id.clone(), thread.live);
            menu = menu.item(item(terminal, "square-terminal").on_click(move |_, _, cx| {
                let live = live.then(|| id.clone());
                continue_in_terminal(model.clone(), live, command.clone(), cwd.clone(), cx)
            }));
        }
        menu = menu.separator();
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
    if let Some(parent) = parent {
        let model = model.clone();
        menu = menu.item(
            item(labels[7], "corner-left-up")
                .on_click(move |_, _, cx| navigate(&model, Route::Thread(parent.clone()), cx)),
        );
    }
    menu = menu.separator();
    {
        // Offered for a conversation that is not loaded too: the export reads it when chosen.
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
    if let Some(command) = resume.filter(|_| !local) {
        let model = model.clone();
        menu = menu.item(
            item(labels[4], "square-terminal").on_click(move |_, _, cx| copy(&model, &command, cx)),
        );
    }
    if let Some(cwd) = cwd {
        let model = model.clone();
        menu = menu.item(item(labels[11], "copy").on_click(move |_, _, cx| copy(&model, &cwd, cx)));
    }
    {
        let (model, id) = (model.clone(), id.clone());
        menu = menu.item(item(&raw_label, "scroll-text").on_click(move |_, _, cx| {
            let id = id.clone();
            model.update(cx, |model, cx| {
                model.act(cx, |store| {
                    store.navigate(Route::Thread(id), false);
                    store.open_drawer(RightDrawer::Raw);
                })
            });
        }));
    }
    if agent.as_ref().is_some_and(|a| a.capabilities.auto_deny)
        && (thread.live || thread.resumable)
        && !thread.archived
    {
        let can_allow = store.can_auto_allow(&thread);
        let seconds = store
            .settings
            .as_ref()
            .map_or(DEFAULT_AUTO_DENY_SECONDS, |s| s.auto_deny_seconds);
        let time = wait(seconds, |key, vars| store.trv(key, vars));
        let deny = store.trv("thread.autoDeny", &[("time", &time)]);
        let (heading, ask, allow) = (
            tr("thread.toolRequests"),
            tr("thread.toolRequestsWait"),
            tr("thread.autoAllow"),
        );
        let (allows, denies) = (thread.auto_allow, thread.auto_deny && !thread.auto_allow);
        let reply = |label: String, checked: bool, deny: bool| {
            let (model, id) = (model.clone(), id.clone());
            let mut patch = serde_json::json!({ "autoDeny": deny });
            if can_allow {
                patch["autoAllow"] = false.into();
            }
            PopupMenuItem::new(label)
                .checked(checked)
                .on_click(move |_, _, cx| update_thread(&model, &id, patch.clone(), cx))
        };
        menu = menu
            .separator()
            .label(heading)
            .item(reply(ask.to_owned(), !allows && !denies, false))
            .item(reply(deny, denies, true));
        if can_allow {
            let (model, id) = (model.clone(), id.clone());
            menu = menu.item(PopupMenuItem::new(allow).checked(allows).on_click(
                move |_, window, cx| {
                    if !allows {
                        dialogs::auto_allow(model.clone(), &id, window, cx)
                    }
                },
            ));
        }
        menu = menu.separator();
    }
    if thread.live || (thread.resumable && !thread.archived) {
        let (model, id, live) = (model.clone(), id.clone(), thread.live);
        menu = menu.item(
            item(labels[12], if live { "unplug" } else { "plug" }).on_click(move |_, _, cx| {
                let id = id.clone();
                model.update(cx, |model, cx| {
                    model.act(cx, |store| {
                        if live {
                            store.request_release(&id)
                        } else {
                            store.attach(&id)
                        }
                    })
                });
            }),
        );
    }
    if manages {
        let supported = agent
            .as_ref()
            .is_some_and(|a| a.capabilities.session_management.delete);
        menu = menu.separator();
        menu = if supported {
            let (model, id) = (model.clone(), id.clone());
            menu.item(
                item(labels[13], "trash")
                    .on_click(move |_, window, cx| dialogs::delete(model.clone(), &id, window, cx)),
            )
        } else {
            let label = labels[13].to_owned();
            let spoken = format!("{label}. {unsupported}");
            menu.item(
                PopupMenuItem::element(move |_, cx| {
                    div().flex().flex_col().child(label.clone()).child(
                        div()
                            .text_xs()
                            .text_color(theme::color(cx, "mutedForeground"))
                            .child(unsupported.clone()),
                    )
                })
                .icon(widgets::lucide("trash"))
                .accessibility_label(spoken)
                .disabled(true),
            )
        };
    }
    menu
}

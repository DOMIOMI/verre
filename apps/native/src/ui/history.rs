//! The dialogs that edit a conversation's history: rollback, branch, new chat and file rewind,
//! as `EditDialog` and `RewindFilesDialog` in `components/chat/Timeline.tsx`.

use gpui_kit::component::{
    Disableable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    spinner::Spinner,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use tokio::sync::oneshot;
use verre_client::{
    format::path_key,
    sidebar::is_quick_chat_folder,
    store::{Route, compose_key},
};
use verre_proto::{ContentBlock, rpc::RewindFilesResult};

use super::{rows, widgets::dp};
use crate::{
    model::{Model, ModelEvent},
    theme,
};

pub enum Edit {
    /// Remove the message and later turns, and put it back in the box.
    Rollback {
        turn: String,
        last_user_message: String,
        content: Vec<ContentBlock>,
    },
    /// Continue before the message in a new branch.
    Fork {
        turn: String,
        content: Vec<ContentBlock>,
    },
    /// Start over with the first message.
    NewThread { content: Vec<ContentBlock> },
}

struct EditDialog {
    model: Entity<Model>,
    thread: String,
    edit: Edit,
    busy: bool,
    /// The rollback was refused while background work runs; confirming releases it.
    background: bool,
}

impl EditDialog {
    fn title(&self, cx: &App) -> &'static str {
        let store = &self.model.read(cx).store;
        store.tr(match self.edit {
            Edit::Rollback { .. } if self.background => "thread.detachBackgroundTitle",
            Edit::Rollback { .. } => "history.rollbackTitle",
            Edit::Fork { .. } => "history.editInBranchTitle",
            Edit::NewThread { .. } => "history.editInNewChatTitle",
        })
    }

    fn not_restored(&self, cx: &mut Context<Self>) {
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                let text = store.tr("history.imagesNotRestored");
                store.toast_info(text);
            })
        });
    }

    fn focus_box(&self, key: String, cx: &mut Context<Self>) {
        self.model
            .update(cx, |_, cx| cx.emit(ModelEvent::FocusComposer(key)));
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let thread = self.thread.clone();
        match &self.edit {
            Edit::Rollback {
                turn,
                last_user_message,
                content,
            } => {
                let (turn, last, content) =
                    (turn.clone(), last_user_message.clone(), content.clone());
                let background = self.background;
                let (sender, answer) = oneshot::channel();
                self.busy = true;
                let id = thread.clone();
                self.model.update(cx, |model, cx| {
                    model.act(cx, |store| {
                        store.rollback_thread(
                            &id,
                            &turn,
                            &last,
                            &content,
                            background,
                            move |_, keep, restored, refused| {
                                let _ = sender.send((keep, restored, refused));
                            },
                        )
                    })
                });
                cx.spawn_in(window, async move |this, cx| {
                    let Ok((keep, restored, refused)) = answer.await else {
                        return;
                    };
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.busy = false;
                        this.background = refused;
                        if keep {
                            if !restored {
                                this.not_restored(cx);
                            }
                            window.close_dialog(cx);
                            this.focus_box(thread, cx);
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Edit::Fork { turn, content } => {
                let (turn, content) = (turn.clone(), content.clone());
                let (sender, answer) = oneshot::channel();
                self.busy = true;
                self.model.update(cx, |model, cx| {
                    model.act(cx, |store| {
                        store.fork_thread(&thread, Some(&turn), Some(content), move |_, result| {
                            let _ = sender.send(result);
                        })
                    })
                });
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(result) = answer.await else {
                        return;
                    };
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.busy = false;
                        if let Some(restored) = result {
                            if !restored {
                                this.not_restored(cx);
                            }
                            window.close_dialog(cx);
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Edit::NewThread { content } => {
                let content = content.clone();
                window.close_dialog(cx);
                let store = &self.model.read(cx).store;
                let Some(summary) = store
                    .threads
                    .get(&thread)
                    .or_else(|| store.open.get(&thread).map(|o| &o.summary))
                else {
                    return;
                };
                let cwd = summary.cwd.clone().filter(|c| !c.trim().is_empty());
                let agent = summary.agent_id.clone();
                let project = cwd
                    .filter(|c| !is_quick_chat_folder(c, &store.projects, store.app.as_ref()))
                    .map(|cwd| {
                        store
                            .projects
                            .iter()
                            .find(|p| path_key(&p.path) == path_key(&cwd))
                            .map_or(cwd, |p| p.path.clone())
                    });
                let key = compose_key(project.as_deref());
                let restored = self.model.update(cx, |model, cx| {
                    model.act(cx, |store| {
                        let restored = store.restore_draft(&key, &content);
                        store.navigate(
                            Route::New {
                                project,
                                agent: Some(agent),
                            },
                            false,
                        );
                        restored
                    })
                });
                if !restored {
                    self.not_restored(cx);
                }
                self.focus_box(key, cx);
            }
        }
        cx.notify();
    }
}

impl Render for EditDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = &self.model.read(cx).store;
        let release = matches!(self.edit, Edit::Rollback { .. }) && self.background;
        let body = store.tr(match self.edit {
            Edit::Rollback { .. } => "history.rollbackBody",
            Edit::Fork { .. } => "history.editInBranchBody",
            Edit::NewThread { .. } => "history.editInNewChatBody",
        });
        let action = store.tr(match self.edit {
            Edit::Rollback { .. } if release => "history.releaseAndEdit",
            Edit::Rollback { .. } => "history.rollbackConfirm",
            Edit::Fork { .. } => "history.editInBranchConfirm",
            Edit::NewThread { .. } => "history.editInNewChatConfirm",
        });
        let warning = store.tr("thread.detachBackgroundBody");
        let cancel = store.tr("common.cancel");
        let muted = theme::color(cx, "mutedForeground");
        let button = Button::new("confirm-edit")
            .label(action)
            .loading(self.busy)
            .disabled(self.busy)
            .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx)));
        let button = if release {
            button.danger()
        } else {
            button.primary()
        };
        div()
            .flex()
            .flex_col()
            .gap(dp(16.))
            .text_sm()
            .when(release, |d| {
                d.child(
                    div()
                        .text_color(theme::color(cx, "warningForeground"))
                        .child(warning),
                )
            })
            .child(div().text_color(muted).child(body))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(dp(8.))
                    .child(
                        Button::new("cancel-edit")
                            .ghost()
                            .label(cancel)
                            .disabled(self.busy)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(button),
            )
    }
}

/// Asks before changing the history; the dialog stays while the agent works.
pub fn edit(model: Entity<Model>, thread: String, edit: Edit, window: &mut Window, cx: &mut App) {
    let dialog = cx.new(|_| EditDialog {
        model,
        thread,
        edit,
        busy: false,
        background: false,
    });
    window.open_dialog(cx, move |frame, _, cx| {
        let state = dialog.read(cx);
        let (title, busy) = (state.title(cx), state.busy);
        frame
            .title(title)
            .w(px(440.))
            .close_button(!busy)
            .overlay_closable(!busy)
            .keyboard(!busy)
            .child(dialog.clone())
    });
}

enum Rewind {
    Checking,
    /// The preview, or the refusal of the rewind itself; `None` where there is no preview.
    Ready(Option<RewindFilesResult>),
    Failed(String),
    /// Done, leaving some files alone.
    Skipped(u64),
}

struct RewindDialog {
    model: Entity<Model>,
    thread: String,
    user_message: String,
    state: Rewind,
    busy: bool,
}

impl RewindDialog {
    fn run(&mut self, dry_run: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (thread, message) = (self.thread.clone(), self.user_message.clone());
        let (sender, answer) = oneshot::channel();
        self.busy = !dry_run;
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.rewind_files(&thread, &message, dry_run, move |_, result| {
                    let _ = sender.send(result);
                })
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(result) = answer.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Err(error) => this.state = Rewind::Failed(error.message),
                    Ok(result) if dry_run || !result.can_rewind => {
                        this.state = Rewind::Ready(Some(result));
                    }
                    Ok(result) if result.skipped_links > 0 => {
                        this.state = Rewind::Skipped(result.skipped_links);
                    }
                    Ok(_) => {
                        this.model.update(cx, |model, cx| {
                            model.act(cx, |store| {
                                let text = store.tr("history.rewound");
                                store.toast_success(text);
                            })
                        });
                        window.close_dialog(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Why the files cannot be rewound.
    fn failure(&self, cx: &App) -> Option<String> {
        match &self.state {
            Rewind::Failed(message) => Some(message.clone()),
            Rewind::Ready(Some(result)) if !result.can_rewind => {
                let store = &self.model.read(cx).store;
                Some(
                    result
                        .error
                        .clone()
                        .unwrap_or_else(|| store.tr("history.rewindUnavailable").to_owned()),
                )
            }
            _ => None,
        }
    }

    fn preview(&self, result: &RewindFilesResult, cx: &App) -> Div {
        let store = &self.model.read(cx).store;
        let muted = theme::color(cx, "mutedForeground");
        if result.files_changed.is_empty() {
            return div()
                .text_color(muted)
                .child(store.tr("history.rewindNoFiles"));
        }
        let (added, removed) = (
            result.insertions.unwrap_or(0),
            result.deletions.unwrap_or(0),
        );
        div()
            .flex()
            .flex_col()
            .gap(dp(8.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(dp(8.))
                    .text_xs()
                    .text_color(muted)
                    .child(store.trv(
                        "history.rewindFileList",
                        &[("n", &result.files_changed.len().to_string())],
                    ))
                    .when(added + removed > 0, |d| {
                        d.child(rows::diff_counts(added, removed, cx))
                    }),
            )
            .child(
                div()
                    .id("rewind-files")
                    .max_h(dp(192.))
                    .overflow_y_scroll()
                    .rounded(dp(8.))
                    .border_1()
                    .border_color(theme::color(cx, "border"))
                    .bg(theme::color(cx, "muted").opacity(0.4))
                    .px(dp(12.))
                    .py(dp(8.))
                    .font_family(rows::mono(cx))
                    .text_xs()
                    .children(result.files_changed.iter().enumerate().map(|(i, file)| {
                        super::widgets::with_tooltip(
                            div()
                                .id(("rewind-file", i))
                                .truncate()
                                .py(dp(2.))
                                .child(file.clone()),
                            file.clone(),
                        )
                    })),
            )
    }
}

impl Render for RewindDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let failure = self.failure(cx);
        let ready = matches!(self.state, Rewind::Ready(_)) && failure.is_none();
        let store = &self.model.read(cx).store;
        let muted = theme::color(cx, "mutedForeground");
        let (body, confirm, cancel, close) = (
            store.tr("history.rewindBody"),
            store.tr("history.rewindConfirm"),
            store.tr("common.cancel"),
            store.tr("common.close"),
        );
        let notice = |color: &str, surface: &str, text: String| {
            div()
                .rounded(dp(8.))
                .border_1()
                .border_color(theme::color(cx, color).opacity(0.3))
                .bg(theme::color(cx, surface).opacity(0.5))
                .px(dp(12.))
                .py(dp(8.))
                .text_color(theme::color(cx, color))
                .child(text)
        };
        let content = match &self.state {
            Rewind::Skipped(count) => notice(
                "warningForeground",
                "warningSurface",
                store.trv("history.rewoundSkipped", &[("n", &count.to_string())]),
            )
            .into_any_element(),
            Rewind::Checking => div()
                .flex()
                .items_center()
                .gap(dp(8.))
                .text_color(muted)
                .child(Spinner::new().xsmall())
                .child(store.tr("history.checking"))
                .into_any_element(),
            _ => match (&failure, &self.state) {
                (Some(failure), _) => {
                    notice("errorForeground", "background", failure.clone()).into_any_element()
                }
                (None, Rewind::Ready(Some(result))) => self.preview(result, cx).into_any_element(),
                _ => div().into_any_element(),
            },
        };
        let buttons = div().flex().justify_end().gap(dp(8.));
        let buttons = if ready {
            buttons
                .child(
                    Button::new("cancel-rewind")
                        .ghost()
                        .label(cancel)
                        .disabled(self.busy)
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
                .child(
                    Button::new("confirm-rewind")
                        .primary()
                        .label(confirm)
                        .loading(self.busy)
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, window, cx| this.run(false, window, cx))),
                )
        } else {
            buttons.child(
                Button::new("close-rewind")
                    .ghost()
                    .label(close)
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
        };
        div()
            .flex()
            .flex_col()
            .gap(dp(16.))
            .text_sm()
            .when(ready, |d| d.child(div().text_color(muted).child(body)))
            .child(content)
            .child(buttons)
    }
}

/// Restores tracked files to how they were before a message, previewing where the agent can.
pub fn rewind(
    model: Entity<Model>,
    thread: String,
    user_message: String,
    can_preview: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let dialog = cx.new(|_| RewindDialog {
        model,
        thread,
        user_message,
        state: if can_preview {
            Rewind::Checking
        } else {
            Rewind::Ready(None)
        },
        busy: false,
    });
    if can_preview {
        dialog.update(cx, |this, cx| this.run(true, window, cx));
    }
    window.open_dialog(cx, move |frame, _, cx| {
        let state = dialog.read(cx);
        let busy = state.busy;
        let title = state.model.read(cx).store.tr(match state.state {
            Rewind::Skipped(_) => "history.rewound",
            _ => "history.rewindTitle",
        });
        frame
            .title(title)
            .w(px(440.))
            .close_button(!busy)
            .overlay_closable(!busy)
            .keyboard(!busy)
            .child(dialog.clone())
    });
}

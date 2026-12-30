//! Storage: where Verre keeps what it keeps, how much that is, and the folders the user may
//! move.

use gpui_kit::component::{Disableable as _, Sizable as _, button::Button};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    format::{bytes, display_path},
    store::Store,
};
use verre_proto::rpc::{OpenTarget, StorageFolder, StorageKind, StoragePartKind};

use super::{
    SettingsView,
    parts::{group, rich_row, section_title},
};
use crate::{
    theme,
    ui::{rows, widgets, widgets::dp},
};

#[derive(Default)]
pub(super) struct State {
    changing: Option<StorageKind>,
    clearing: bool,
}

fn part_label(kind: StoragePartKind) -> (&'static str, Option<&'static str>) {
    match kind {
        StoragePartKind::Index => ("storage.index", Some("storage.indexHint")),
        StoragePartKind::Diagnostics => ("storage.diagnostics", Some("storage.diagnosticsHint")),
        StoragePartKind::Attachments => ("storage.attachments", Some("storage.attachmentsHint")),
        StoragePartKind::Browser => ("storage.browser", None),
        StoragePartKind::Other => ("storage.other", None),
    }
}

/// The folder's path and size, above whatever says what it holds.
fn folder_hint(folder: &StorageFolder, note: Option<AnyElement>, cx: &App) -> AnyElement {
    // A word joiner keeps a drive letter with the path; line breaking would strand "C:".
    let path = display_path(Some(&folder.path)).replacen(":\\", ":\u{2060}\\", 1);
    // One run of text, so the size follows the path on whatever line it ends.
    // A family override only takes runs that lie inside it, so the path is made its own run.
    let line = StyledText::new(format!("{path} · {}", bytes(folder.bytes)))
        .with_highlights([(0..path.len(), HighlightStyle::default())])
        .with_font_family_overrides([(0..path.len(), rows::mono(cx))]);
    div()
        .flex()
        .flex_col()
        .child(div().child(line))
        .children(note.map(|note| div().mt(dp(2.)).child(note)))
        .into_any_element()
}

impl SettingsView {
    fn choose_folder(&mut self, kind: StorageKind, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let chosen = receiver.await;
            let _ = this.update(cx, |this, cx| match chosen {
                Ok(Ok(Some(mut paths))) => {
                    if let Some(path) = paths.pop() {
                        this.move_folder(kind, Some(path.to_string_lossy().into_owned()), cx);
                    }
                }
                Ok(Err(error)) => this.act(cx, |store| store.toast_error(error.to_string())),
                _ => {}
            });
        })
        .detach();
    }

    fn move_folder(&mut self, kind: StorageKind, path: Option<String>, cx: &mut Context<Self>) {
        self.storage.changing = Some(kind);
        cx.notify();
        let view = cx.weak_entity();
        let (sender, moved) = tokio::sync::oneshot::channel();
        self.act(cx, |store| {
            store.change_storage(kind, path, move |_| {
                let _ = sender.send(());
            })
        });
        cx.spawn(async move |_, cx| {
            let _ = moved.await;
            let _ = view.update(cx, |this, cx| {
                this.storage.changing = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_diagnostics(&mut self, cx: &mut Context<Self>) {
        self.storage.clearing = true;
        cx.notify();
        let (sender, cleared) = tokio::sync::oneshot::channel();
        self.act(cx, |store| {
            store.clear_diagnostics(move |_| {
                let _ = sender.send(());
            })
        });
        cx.spawn(async move |this, cx| {
            let _ = cleared.await;
            let _ = this.update(cx, |this, cx| {
                this.storage.clearing = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// The buttons of a folder row; `kind` is set for the folders the user may move.
    #[allow(clippy::too_many_arguments)]
    fn folder_actions(
        &self,
        key: String,
        folder: &StorageFolder,
        kind: Option<StorageKind>,
        open: bool,
        busy: bool,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let store: &Store = &self.model.read(cx).store;
        let open_label = store.tr("open.folder");
        let default_label = store.tr("storage.useDefault");
        let change = store.tr("storage.change");
        let mut buttons = Vec::new();
        if open && folder.bytes > 0 {
            let path = folder.path.clone();
            buttons.push(
                widgets::icon_button(
                    ElementId::Name(format!("open:{key}").into()),
                    "folder-open",
                    open_label,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.act(cx, |store| {
                        store.open_external(&path, OpenTarget::Folder, None, None)
                    })
                }))
                .into_any_element(),
            );
        }
        if let Some(kind) = kind {
            if folder.custom {
                buttons.push(
                    widgets::icon_button(
                        ElementId::Name(format!("default:{key}").into()),
                        "rotate-ccw",
                        default_label,
                        cx,
                    )
                    .disabled(locked)
                    .on_click(cx.listener(move |this, _, _, cx| this.move_folder(kind, None, cx)))
                    .into_any_element(),
                );
            }
            buttons.push(
                Button::new(ElementId::Name(format!("change:{key}").into()))
                    .outline()
                    .small()
                    .label(change)
                    .loading(busy)
                    .disabled(locked)
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_folder(kind, cx)))
                    .into_any_element(),
            );
        }
        (!buttons.is_empty()).then(|| {
            div()
                .flex()
                .items_center()
                .gap(dp(8.))
                .children(buttons)
                .into_any_element()
        })
    }

    fn data_parts(&self, remote: bool, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let clearing = self.storage.clearing;
        let clear = SharedString::from(store.tr("storage.clear"));
        let foreground = theme::color(cx, "foreground");
        let parts = store
            .storage
            .as_ref()
            .map(|status| status.data_parts.clone())
            .unwrap_or_default();
        let lines: Vec<(StoragePartKind, String, Option<&'static str>)> = parts
            .iter()
            .map(|part| {
                let (label, hint) = part_label(part.kind);
                (
                    part.kind,
                    format!("{} · {}", store.tr(label), bytes(part.bytes)),
                    hint.map(|hint| store.tr(hint)),
                )
            })
            .collect();
        div()
            .mt(dp(2.))
            .flex()
            .flex_col()
            .gap(dp(2.))
            .children(lines.into_iter().map(|(kind, size, hint)| {
                div()
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap_x(dp(6.))
                    .child(div().child(size))
                    .children(hint.map(|hint| div().min_w_0().child(hint)))
                    .when(kind == StoragePartKind::Diagnostics && !remote, |d| {
                        d.child(
                            div()
                                .id("clear-diagnostics")
                                .text_color(foreground)
                                .child(clear.clone())
                                .when(clearing, |d| d.opacity(0.5))
                                .when(!clearing, |d| {
                                    d.cursor_pointer().hover(|s| s.underline()).on_click(
                                        cx.listener(|this, _, _, cx| this.clear_diagnostics(cx)),
                                    )
                                }),
                        )
                    })
            }))
            .into_any_element()
    }

    pub(super) fn storage_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let [
            title,
            host_only,
            quick,
            quick_hint,
            earlier,
            voice,
            voice_hint,
            data,
            moving_label,
            retry,
            index_unavailable,
        ] = [
            "settings.storage",
            "settings.hostOnly",
            "storage.quickChats",
            "storage.quickChatsHint",
            "storage.earlierQuickChats",
            "storage.voice",
            "storage.voiceHint",
            "storage.data",
            "voice.moving",
            "common.retry",
            "storage.indexUnavailable",
        ]
        .map(t);
        let muted = theme::color(cx, "mutedForeground");
        let failed = theme::color(cx, "errorForeground");
        let Some(status) = store.storage.clone() else {
            return match store.storage_error.clone() {
                Some(error) => div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(dp(12.))
                    .child(div().min_w_0().text_sm().text_color(failed).child(error))
                    .child(
                        Button::new("storage-retry")
                            .outline()
                            .small()
                            .label(retry)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(cx, |store| store.refresh_storage())
                            })),
                    )
                    .into_any_element(),
                None => div()
                    .my(dp(40.))
                    .flex()
                    .justify_center()
                    .child(widgets::spinner().color(muted))
                    .into_any_element(),
            };
        };
        let remote = store.app.as_ref().is_some_and(|app| app.remote_client);
        let local = store.app.is_some() && !remote && store.host.is_none();
        let index_error = store.app.as_ref().and_then(|app| app.index_error.clone());
        let settings_problem = store
            .app
            .as_ref()
            .and_then(|app| app.settings_problem.as_ref())
            .map(|problem| store.settings_problem_text(problem));
        let moving = store
            .voice_progress
            .clone()
            .filter(|progress| progress.stage == "moving" && !progress.done);
        let changing = self.storage.changing;
        let locked = remote || changing.is_some() || moving.is_some();

        let actions = self.folder_actions(
            "quick".into(),
            &status.quick_chats,
            Some(StorageKind::QuickChats),
            local,
            changing == Some(StorageKind::QuickChats),
            locked,
            cx,
        );
        let note = div().child(quick_hint).into_any_element();
        let hint = folder_hint(&status.quick_chats, Some(note), cx);
        let mut entries = vec![rich_row(quick, Some(hint), actions, cx)];
        for (at, folder) in status
            .earlier_quick_chats
            .iter()
            .filter(|folder| folder.bytes > 0)
            .enumerate()
        {
            let actions = self.folder_actions(
                format!("earlier-{at}"),
                folder,
                None,
                local,
                false,
                locked,
                cx,
            );
            let hint = folder_hint(folder, None, cx);
            entries.push(rich_row(earlier.clone(), Some(hint), actions, cx));
        }
        let actions = self.folder_actions(
            "voice".into(),
            &status.voice,
            Some(StorageKind::Voice),
            local,
            changing == Some(StorageKind::Voice) || moving.is_some(),
            locked,
            cx,
        );
        let note = div().child(voice_hint).into_any_element();
        let hint = folder_hint(&status.voice, Some(note), cx);
        entries.push(rich_row(voice, Some(hint), actions, cx));
        if let Some(progress) = moving {
            let share = if progress.total_bytes > 0 {
                (progress.downloaded_bytes as f32 / progress.total_bytes as f32).min(1.)
            } else {
                0.
            };
            entries.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(dp(6.))
                    .px(dp(16.))
                    .py(dp(12.))
                    .child(
                        div()
                            .w_full()
                            .h(dp(6.))
                            .rounded_full()
                            .overflow_hidden()
                            .bg(theme::color(cx, "muted"))
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(share))
                                    .bg(theme::color(cx, "primary")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .text_xs()
                            .text_color(muted)
                            .child(moving_label)
                            .child(format!(
                                "{} / {}",
                                bytes(progress.downloaded_bytes),
                                bytes(progress.total_bytes)
                            )),
                    )
                    .into_any_element(),
            );
        }
        let actions =
            self.folder_actions("data".into(), &status.data, None, local, false, locked, cx);
        let parts = self.data_parts(remote, cx);
        let hint = folder_hint(&status.data, Some(parts), cx);
        entries.push(rich_row(data, Some(hint), actions, cx));

        div()
            .flex()
            .flex_col()
            .child(section_title(title, None))
            .when(remote, |d| {
                d.child(
                    div()
                        .mb(dp(12.))
                        .text_xs()
                        .text_color(muted)
                        .child(host_only),
                )
            })
            .child(group(entries, cx))
            .when_some(index_error, |d, error| {
                d.child(
                    div()
                        .mt(dp(12.))
                        .text_xs()
                        .text_color(failed)
                        .child(format!("{index_unavailable} {error}")),
                )
            })
            .when_some(settings_problem, |d, problem| {
                d.child(
                    div()
                        .mt(dp(12.))
                        .text_xs()
                        .whitespace_normal()
                        .text_color(failed)
                        .child(problem),
                )
            })
            .into_any_element()
    }
}

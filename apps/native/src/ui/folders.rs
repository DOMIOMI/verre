//! The folder browser (`FolderBrowser.tsx`): the core lists directories, the path field is the
//! choice, and the system dialog is one button away.

use std::{collections::HashMap, rc::Rc};

use gpui_kit::component::{
    Disableable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_proto::rpc::FsListResult;

use super::{rows, widgets, widgets::dp};
use crate::{model::Model, theme};

type Choose = Rc<dyn Fn(String, &mut App)>;

/// The folder last listed on each computer; the browser opens there again.
#[derive(Default)]
struct LastFolder(HashMap<Option<String>, String>);

impl Global for LastFolder {}

struct FolderBrowser {
    model: Entity<Model>,
    host: Option<String>,
    input: Entity<InputState>,
    listing: Option<FsListResult>,
    loading: bool,
    /// Why the folder asked for last cannot be shown.
    problem: Option<SharedString>,
    /// Late answers lose to newer requests.
    latest: u64,
    choose: Choose,
    _subscription: Subscription,
}

pub fn browse(
    model: Entity<Model>,
    window: &mut Window,
    cx: &mut App,
    choose: impl Fn(String, &mut App) + 'static,
) {
    let title = model.read(cx).store.tr("folder.title");
    let choose: Choose = Rc::new(choose);
    let browser = cx.new(|cx| FolderBrowser::new(model, choose, window, cx));
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title(title)
            .w(px(576.))
            // Enter opens the typed path; it does not close the dialog.
            .on_ok(|_, _, _| false)
            .child(browser.clone())
    });
}

impl FolderBrowser {
    fn new(
        model: Entity<Model>,
        choose: Choose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = &model.read(cx).store;
        let (placeholder, host) = (store.tr("folder.drives"), store.host.clone());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    let typed = this.typed(cx);
                    this.show(Some(typed), false, window, cx);
                }
                InputEvent::Change => {
                    this.problem = None;
                    cx.notify();
                }
                _ => {}
            },
        );
        let mut this = Self {
            model,
            host,
            input,
            listing: None,
            loading: false,
            problem: None,
            latest: 0,
            choose,
            _subscription: subscription,
        };
        let last = cx.default_global::<LastFolder>().0.get(&this.host).cloned();
        this.show(last, false, window, cx);
        this
    }

    fn typed(&self, cx: &App) -> String {
        self.input.read(cx).value().trim().to_owned()
    }

    /// Lists a folder, and with `then_choose` picks it once it reads.
    fn show(
        &mut self,
        path: Option<String>,
        then_choose: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.latest += 1;
        let id = self.latest;
        self.loading = true;
        self.problem = None;
        let params = match &path {
            Some(path) => serde_json::json!({ "path": path }),
            None => serde_json::json!({}),
        };
        let receiver = self.model.update(cx, |model, cx| {
            model.ask::<FsListResult>(cx, "fs.list", params)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if id != this.latest {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(Ok(listing)) => {
                        cx.default_global::<LastFolder>()
                            .0
                            .insert(this.host.clone(), listing.path.clone());
                        let shown = listing.path.clone();
                        this.input
                            .update(cx, |input, cx| input.set_value(shown, window, cx));
                        let chosen = listing.path.clone();
                        this.listing = Some(listing);
                        if then_choose && !chosen.is_empty() {
                            this.pick(chosen, window, cx);
                        }
                    }
                    Ok(Err(error)) => this.problem = Some(error.message.into()),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn pick(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        // Whatever is still loading no longer counts.
        self.latest += 1;
        window.close_dialog(cx);
        (self.choose)(path, cx);
    }

    /// A typed path that was not opened yet is opened before it is chosen.
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.input.read(cx).value().to_string();
        match &self.listing {
            Some(listing) if listing.path == typed && !typed.is_empty() => {
                self.pick(typed, window, cx)
            }
            _ => self.show(Some(typed.trim().to_owned()), true, window, cx),
        }
    }

    fn system(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.pop() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.pick(path.to_string_lossy().into_owned(), window, cx)
            });
        })
        .detach();
    }
}

impl Render for FolderBrowser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = &self.model.read(cx).store;
        let up = store.tr("folder.up");
        let empty = store.tr("folder.empty");
        let system = store.tr("folder.systemPicker");
        let cancel = store.tr("common.cancel");
        let choose = store.tr("folder.choose");
        let local = store.host.is_none();
        let muted = theme::color(cx, "mutedForeground");
        let accent = theme::color(cx, "accent");
        let parent = self.listing.as_ref().and_then(|l| l.parent.clone());
        let roots = self.listing.as_ref().is_some_and(|l| l.path.is_empty());
        let blank = self.typed(cx).is_empty();
        let centred = || {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(muted)
        };
        let list: AnyElement = if self.loading {
            centred()
                .child(widgets::spinner().color(theme::color(cx, "mutedForeground")))
                .into_any_element()
        } else {
            match &self.listing {
                Some(listing) if listing.entries.is_empty() => {
                    centred().child(empty).into_any_element()
                }
                Some(listing) => div()
                    .id("folder-list")
                    .size_full()
                    .overflow_y_scroll()
                    .children(listing.entries.iter().enumerate().map(|(index, entry)| {
                        let icon = if roots {
                            "hard-drive"
                        } else if entry.is_dir {
                            "folder"
                        } else {
                            "file"
                        };
                        let path = entry.path.clone();
                        div()
                            .id(("folder", index))
                            .flex()
                            .items_center()
                            .gap(dp(8.))
                            .h(dp(32.))
                            .px(dp(8.))
                            .rounded(dp(6.))
                            .child(widgets::icon(icon, 16., muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(entry.name.clone()),
                            )
                            .when(!entry.is_dir, |d| d.text_color(muted.opacity(0.7)))
                            .when(entry.is_dir, |d| {
                                d.role(Role::Button)
                                    .aria_label(SharedString::from(entry.name.clone()))
                                    .child(widgets::icon("chevron-right", 14., muted))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(accent))
                                    .tab_index(0)
                                    .focus_visible(|s| s.bg(accent))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.show(Some(path.clone()), false, window, cx)
                                    }))
                            })
                    }))
                    .into_any_element(),
                None => div().into_any_element(),
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(dp(12.))
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(8.))
                    .child(
                        widgets::icon_button("parent-folder", "arrow-up", up, cx)
                            .outline()
                            .disabled(parent.is_none())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(parent) = parent.clone() {
                                    this.show(Some(parent), false, window, cx);
                                }
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .font_family(rows::mono(cx))
                            .text_xs()
                            .child(Input::new(&self.input)),
                    ),
            )
            .children(self.problem.clone().map(|problem| {
                div()
                    .id("folder-problem")
                    .role(Role::Alert)
                    .aria_label(problem.clone())
                    .text_xs()
                    .whitespace_normal()
                    .text_color(theme::color(cx, "errorForeground"))
                    .child(problem)
            }))
            .child(
                div()
                    .h(dp(320.))
                    .p(dp(4.))
                    .rounded(dp(8.))
                    .border_1()
                    .border_color(theme::color(cx, "border"))
                    .child(list),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(dp(8.))
                    .child(div().when(local, |d| {
                        d.child(
                            Button::new("folder-system")
                                .ghost()
                                .small()
                                .icon(widgets::lucide("folder-open"))
                                .label(system)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.system(window, cx)),
                                ),
                        )
                    }))
                    .child(
                        div()
                            .flex()
                            .gap(dp(8.))
                            .child(
                                Button::new("folder-cancel")
                                    .ghost()
                                    .label(cancel)
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("folder-choose")
                                    .primary()
                                    .label(choose)
                                    .disabled(self.loading || blank)
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.confirm(window, cx)),
                                    ),
                            ),
                    ),
            )
    }
}

//! The new thread page's folder list (`ProjectPicker.tsx`): search, quick chat first, quiet
//! folders under their own heading, and "Add folder" below.

use std::rc::Rc;

use gpui_kit::base::input::{Enter, MoveDown, MoveUp};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    format::{path_key, project_place, tilde_path},
    sidebar::{folder_choices, is_quick_chat_folder, is_scratch_or_temp},
    updates,
};
use verre_proto::Project;

use super::{rows, widgets, widgets::dp};
use crate::{
    model::{Model, now_ms},
    theme,
};

/// `None` is a quick chat.
type Pick = Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;
type Add = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct ProjectMenu {
    model: Entity<Model>,
    input: Entity<InputState>,
    selected: Option<String>,
    /// The highlighted row; a search starts on the first match.
    active: Option<usize>,
    scroll: ScrollHandle,
    opened: i64,
    pick: Pick,
    add: Add,
    _subscription: Subscription,
}

/// One pickable row.
#[derive(Clone)]
enum Entry {
    Quick,
    Folder(Project),
}

impl ProjectMenu {
    pub fn new(
        model: Entity<Model>,
        pick: impl Fn(Option<String>, &mut Window, &mut App) + 'static,
        add: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = &model.read(cx).store;
        let selected = store.new_thread_cwd();
        let placeholder = format!("{}…", store.tr("composer.project"));
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscription = cx.subscribe(&input, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let searching = !input.read(cx).value().trim().is_empty();
                this.active = searching.then_some(0);
                this.scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        });
        Self {
            model,
            input,
            selected,
            active: None,
            scroll: ScrollHandle::new(),
            opened: now_ms(),
            pick: Rc::new(pick),
            add: Rc::new(add),
            _subscription: subscription,
        }
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }

    /// Rows in order, with the headings and separators before them.
    fn entries(&self, cx: &App) -> (Vec<Entry>, usize, usize) {
        let store = &self.model.read(cx).store;
        let app = store.app.as_ref();
        let home = app.map(|a| a.home_dir.as_str()).unwrap_or_default();
        let listed = store.projects.iter().filter(|p| {
            p.exists
                && !p.hidden
                && !is_scratch_or_temp(&p.path)
                && !is_quick_chat_folder(&p.path, &store.projects, app)
        });
        let found = folder_choices(
            listed,
            &self.input.read(cx).value(),
            store.tr("composer.quickChat"),
            home,
            store.ui.sidebar_activity_days,
            self.selected.as_deref(),
            self.opened,
        );
        let mut entries = Vec::new();
        if found.quick {
            entries.push(Entry::Quick);
        }
        let quick = entries.len();
        entries.extend(found.recent.iter().map(|p| Entry::Folder((*p).clone())));
        let older_at = entries.len();
        let older = found.older.len();
        entries.extend(found.older.iter().map(|p| Entry::Folder((*p).clone())));
        (
            entries,
            quick,
            if older > 0 { older_at } else { usize::MAX },
        )
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let (entries, quick, older_at) = self.entries(cx);
        let len = entries.len() as isize;
        if len == 0 {
            return;
        }
        let next = match self.active {
            Some(active) => (active as isize + delta).rem_euclid(len),
            None if delta > 0 => 0,
            None => len - 1,
        } as usize;
        self.active = Some(next);
        // Separators and the heading are children of the list too.
        let extra = usize::from(quick == 1 && next >= 1) + 2 * usize::from(next >= older_at);
        self.scroll.scroll_to_item(next + extra);
        cx.notify();
    }

    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (entries, ..) = self.entries(cx);
        let path = match entries.get(index) {
            Some(Entry::Quick) => None,
            Some(Entry::Folder(project)) => Some(project.path.clone()),
            None => return,
        };
        let pick = self.pick.clone();
        window.defer(cx, move |window, cx| pick(path, window, cx));
    }
}

impl Render for ProjectMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (entries, quick, older_at) = self.entries(cx);
        let store = &self.model.read(cx).store;
        let home = store
            .app
            .as_ref()
            .map(|a| a.home_dir.clone())
            .unwrap_or_default();
        let quick_name = store.tr("composer.quickChat");
        let none = store.tr("composer.noProjects");
        let add_label = store.tr("composer.addFolder");
        let remote =
            (!updates::manages(store.app.as_ref())).then(|| store.tr("remote.addFolderLocal"));
        let older_label = store.trv(
            "sidebar.olderProjects",
            &[("n", &entries.len().saturating_sub(older_at).to_string())],
        );
        let muted = theme::color(cx, "mutedForeground");
        let border = theme::color(cx, "border");
        let accent = theme::color(cx, "accent");
        let selected = self.selected.as_deref().map(path_key);
        let separator = || div().my(dp(4.)).h(px(1.)).bg(border).into_any_element();
        let mut list: Vec<AnyElement> = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            if index == quick && quick == 1 {
                list.push(separator());
            }
            if index == older_at {
                list.push(separator());
                list.push(
                    div()
                        .px(dp(8.))
                        .py(dp(4.))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(muted)
                        .child(older_label.clone())
                        .into_any_element(),
                );
            }
            let row = div()
                .id(("folder-choice", index))
                .flex()
                .flex_none()
                .items_center()
                .gap(dp(10.))
                .px(dp(8.))
                .py(dp(6.))
                .rounded(dp(6.))
                .cursor_pointer()
                .when(self.active == Some(index), |d| d.bg(accent))
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.active != Some(index) {
                        this.active = Some(index);
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.choose(index, window, cx)));
            let place = match &entry {
                Entry::Quick => None,
                Entry::Folder(project) => {
                    project_place(&self.model.read(cx).store.projects, &project.path)
                }
            };
            let spoken = match &entry {
                Entry::Quick => quick_name.to_string(),
                Entry::Folder(project) => {
                    format!("{} · {}", project.name, tilde_path(&project.path, &home))
                }
            };
            let (row, checked) = match entry {
                Entry::Quick => (
                    row.child(widgets::icon("message-square", 16., muted))
                        .child(div().flex_1().min_w_0().truncate().child(quick_name)),
                    selected.is_none(),
                ),
                Entry::Folder(project) => (
                    row.child(widgets::monogram(&project.name, place.as_deref(), cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(project.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_ellipsis_start()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .font_family(rows::mono(cx))
                                        .text_xs()
                                        .text_color(muted)
                                        .child(tilde_path(&project.path, &home)),
                                ),
                        )
                        .when(project.pinned, |d| {
                            d.child(widgets::icon("pin", 12., muted.opacity(0.6)))
                        }),
                    selected.as_deref() == Some(path_key(&project.path).as_str()),
                ),
            };
            let row = row.when(checked, |d| {
                d.child(widgets::icon("check", 14., theme::color(cx, "foreground")))
            });
            let row = row
                .role(Role::ListBoxOption)
                .aria_label(spoken)
                .aria_selected(checked);
            list.push(row.into_any_element());
        }
        div()
            .flex()
            .flex_col()
            .w(dp(384.))
            .text_sm()
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                this.step(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                this.step(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                if let Some(active) = this.active {
                    this.choose(active, window, cx);
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(8.))
                    .px(dp(10.))
                    .border_b_1()
                    .border_color(border)
                    .child(widgets::icon("search", 14., muted))
                    .child(Input::new(&self.input).appearance(false).bordered(false)),
            )
            .child(if entries.is_empty() {
                div()
                    .py(dp(12.))
                    .flex()
                    .justify_center()
                    .text_xs()
                    .text_color(muted)
                    .child(none)
                    .into_any_element()
            } else {
                div()
                    .id("folder-choices")
                    .flex()
                    .flex_col()
                    .max_h(dp(272.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p(dp(4.))
                    .children(list)
                    .into_any_element()
            })
            .child(
                div().border_t_1().border_color(border).p(dp(4.)).child(
                    div()
                        .id("add-folder")
                        .role(Role::Button)
                        .aria_label(add_label)
                        .flex()
                        .items_center()
                        .gap(dp(8.))
                        .px(dp(8.))
                        .py(dp(6.))
                        .rounded(dp(6.))
                        .tab_index(0)
                        .focus_visible(|s| s.bg(accent))
                        .child(widgets::icon("folder-plus", 16., muted))
                        .child(
                            div().flex().flex_col().child(add_label).children(
                                remote.map(|r| div().text_xs().text_color(muted).child(r)),
                            ),
                        )
                        .map(|d| match remote {
                            Some(_) => d.opacity(0.6),
                            None => {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(accent))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let add = this.add.clone();
                                        window.defer(cx, move |window, cx| add(window, cx));
                                    }))
                            }
                        }),
                ),
            )
    }
}

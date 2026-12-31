//! The main window: sidebar, main column, drawer and the overlays above them.

use std::time::Duration;

use gpui_kit::component::{
    Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    format::path_key,
    keyboard::{self, COMMANDS, Command, Press},
    prefs::{
        DRAWER_DEFAULT, DRAWER_MIN, SIDEBAR_DEFAULT, SIDEBAR_MIN, clamp_drawer_width,
        clamp_sidebar_width, clamp_zoom, docked_drawer,
    },
    sidebar::{is_quick_chat_folder, is_scratch_or_temp},
    store::{
        DetachPrompt, DetachReason, RightDrawer, Route, SettingsSection, Status, ToastKind, Undo,
    },
    thread_state,
};

use super::{
    actions as app, chrome, dialogs,
    drawer::Drawer,
    hosts::{self, HostProblem},
    keys,
    lightbox::{Lightbox, Picture},
    new_thread::NewThreadView,
    palette::{PaletteClosed, PaletteView},
    popup::Popup,
    settings::SettingsView,
    sidebar::SidebarView,
    thread::ThreadView,
    timeline::TimelineView,
    timeline_scroll::{self, Touched},
    voice::VoiceControl,
    widgets::{self, dp},
};
use crate::{
    desktop, instance,
    model::{Model, ModelEvent},
    placement, theme,
};

const PLACEMENT_SETTLED: Duration = Duration::from_millis(500);

enum Main {
    Empty,
    Thread(Entity<ThreadView>),
    New(Entity<NewThreadView>),
    Settings(Entity<SettingsView>),
}

impl Main {
    /// Whether this is the view of a route. There is one New thread page and one settings page.
    fn shows(&self, route: &Route, cx: &App) -> bool {
        match (self, route) {
            (Main::Empty, Route::Empty)
            | (Main::New(_), Route::New { .. })
            | (Main::Settings(_), Route::Settings(_)) => true,
            (Main::Thread(view), Route::Thread(id)) => view.read(cx).thread_id == *id,
            _ => false,
        }
    }

    fn element(&self) -> Option<AnyElement> {
        match self {
            Main::Empty => None,
            Main::Thread(view) => Some(view.clone().into_any_element()),
            Main::New(view) => Some(view.clone().into_any_element()),
            Main::Settings(view) => Some(view.clone().into_any_element()),
        }
    }

    fn focus_composer(&self, window: &mut Window, cx: &mut App) {
        match self {
            Main::Thread(view) => view.update(cx, |view, cx| view.focus_composer(window, cx)),
            Main::New(view) => view.update(cx, |view, cx| view.focus_composer(window, cx)),
            Main::Empty | Main::Settings(_) => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Sidebar,
    Drawer,
}

/// Below this the sidebar and drawer slide over the page (the web's `md` breakpoint).
const NARROW_WIDTH: f32 = 768.;
/// Two threads side by side each need this much.
const PANE_MIN: f64 = 480.;
/// How long a new zoom level is named.
const ZOOM_SHOWN: Duration = Duration::from_millis(1200);
/// Wheel pixels for one step of zoom: one notch.
const ZOOM_NOTCH: f32 = 100.;

#[derive(Clone, Copy)]
struct Resize {
    panel: Panel,
    from_x: Pixels,
    from: f64,
    width: f64,
    collapse: bool,
}

struct OpenLightbox {
    view: Entity<Lightbox>,
    /// What had the keyboard before, to give it back.
    previous: Option<FocusHandle>,
    _dismiss: Subscription,
}

pub struct Shell {
    model: Entity<Model>,
    focus: FocusHandle,
    sidebar: Entity<SidebarView>,
    main: Main,
    /// The pane not in use: a second thread, or the New thread page, next to the page.
    beside: Option<Main>,
    /// The click that changed panes gives the keyboard to what it hit.
    pane_clicked: bool,
    route: Option<Route>,
    /// The language the window was last set up for.
    language: Option<&'static str>,
    drawer: Entity<Drawer>,
    resize: Option<Resize>,
    collapsed: bool,
    /// Grows on each collapse or expand, so each one animates once.
    collapses: u64,
    release_prompt: Option<DetachPrompt>,
    /// Shown in place of the page while the shown host refuses this computer.
    problem: Option<Entity<HostProblem>>,
    title: String,
    palette: Option<(Entity<PaletteView>, Subscription)>,
    save_placement: Option<Task<()>>,
    popup: Option<Popup>,
    lightbox: Option<OpenLightbox>,
    /// Present while a new zoom level is named.
    zoomed: Option<Task<()>>,
    /// Wheel movement towards the next step of zoom.
    zoom_wheel: f32,
    /// Grows each time the narrow sidebar opens, so it slides in once.
    overlays: u64,
    overlay_open: bool,
    _subscriptions: Vec<Subscription>,
}

fn dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Wayland reports no return from minimized, so a window that keeps the focus counts as shown. The
/// wait skips the focus a new window may get before a hidden start minimizes it.
fn shown_if_still_active(window: &Window, cx: &mut Context<Shell>) {
    cx.spawn_in(window, async |this, cx| {
        cx.background_executor().timer(Duration::from_secs(1)).await;
        let _ = this.update_in(cx, |this, window, cx| {
            if window.is_window_active() {
                desktop::set_on_screen(true);
                this.act(cx, |store| store.set_visible(true));
            }
        });
    })
    .detach();
}

/// Saves where the window is, then hides it to the tray, or closes it unless background work
/// or an unsaved draft needs a confirmation.
fn may_close(model: &Entity<Model>, window: &mut Window, cx: &mut App) -> bool {
    let core = model.read(cx).backend.core.clone();
    placement::save(&core, window, cx);
    if desktop::close_to_tray(model, window, cx) {
        return false;
    }
    if !core.has_active_work() && !model.read(cx).store.would_lose_drafts() {
        return true;
    }
    ask_quit(model, window, cx);
    false
}

/// Set while the quit confirmation is up, so asking again does not stack another.
struct AskingQuit;

impl Global for AskingQuit {}

/// Asks before quitting stops background work or loses a draft.
pub fn ask_quit(model: &Entity<Model>, window: &mut Window, cx: &mut App) {
    if cx.has_global::<AskingQuit>() {
        return;
    }
    cx.set_global(AskingQuit);
    let store = &model.read(cx).store;
    let losing = store.would_lose_drafts();
    let mut body = store.tr("native.quitBody").to_owned();
    if losing {
        let lost = store.tr("native.quitLosesDrafts");
        let working = model.read(cx).backend.core.has_active_work();
        body = if working {
            format!("{lost} {body}")
        } else {
            lost.to_owned()
        };
    }
    let (title, cancel, quit) = (
        store
            .tr(if losing {
                "native.quitLosesDraftsTitle"
            } else {
                "thread.detachBackgroundTitle"
            })
            .to_owned(),
        store.tr("common.cancel"),
        store.tr("native.quit"),
    );
    dialogs::confirm_closing(
        title,
        body,
        cancel,
        quit,
        true,
        window,
        cx,
        |_, cx| cx.quit(),
        |cx| {
            if cx.has_global::<AskingQuit>() {
                cx.remove_global::<AskingQuit>();
            }
        },
    );
}

impl Shell {
    pub fn new(model: Entity<Model>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sidebar = cx.new(|cx| SidebarView::new(model.clone(), cx));
        let drawer = cx.new(|cx| Drawer::new(model.clone(), window, cx));
        let subscriptions = vec![
            cx.observe_in(&model, window, |this, _, window, cx| this.sync(window, cx)),
            cx.subscribe_in(
                &model,
                window,
                |this, _, event: &ModelEvent, window, cx| match event {
                    ModelEvent::FocusComposer(key) => {
                        // A message box named by its thread takes the keyboard itself.
                        let beside = this.model.read(cx).store.beside() == Some(key.as_str());
                        if !beside {
                            this.focus_composer(window, cx)
                        }
                    }
                    ModelEvent::ThemeChanged => this.apply_theme(window, cx),
                    ModelEvent::FocusSide(_) | ModelEvent::Drop(_) => {}
                    ModelEvent::HostSwitched => this.start_over(window, cx),
                    ModelEvent::Lightbox(picture) => {
                        this.open_lightbox(picture.clone(), window, cx)
                    }
                    ModelEvent::Menu(at, build) => {
                        let popup =
                            Popup::open(*at, build.clone(), window, cx, |this| this.popup = None);
                        this.popup = Some(popup);
                        cx.notify();
                    }
                },
            ),
            // A collapsed sidebar leaves the tree; shortcuts keep working if it held the focus.
            cx.on_focus_lost(window, |this, window, cx| window.focus(&this.focus, cx)),
            cx.observe_window_activation(window, |this, window, cx| {
                let active = window.is_window_active();
                this.act(cx, |store| store.set_focused(active));
                if active {
                    this.model.read(cx).backend.wake();
                    if cfg!(target_os = "linux") {
                        shown_if_still_active(window, cx);
                    }
                } else {
                    if let Some(voice) = this.voice(cx) {
                        voice.update(cx, |voice, cx| voice.blur(window, cx));
                    }
                    this.act(cx, |store| store.flush());
                }
            }),
            cx.observe_window_visibility(window, |this, visibility, _, cx| {
                let visible = visibility == WindowVisibility::Visible;
                this.act(cx, |store| store.set_visible(visible));
            }),
            cx.observe_window_appearance(window, |this, window, cx| {
                let system_dark = dark(window.appearance());
                this.model
                    .update(cx, |model, _| model.system_dark = system_dark);
                this.apply_theme(window, cx);
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                this.measure(window, cx);
                cx.notify();
                // Replacing the task drops the previous one, so only a settled window is saved.
                this.save_placement = Some(cx.spawn_in(window, async |this, cx| {
                    cx.background_executor().timer(PLACEMENT_SETTLED).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        let core = this.model.read(cx).backend.core.clone();
                        placement::save(&core, window, cx);
                    });
                }));
            }),
        ];
        let weak = model.clone();
        window.on_window_should_close(cx, move |window, cx| may_close(&weak, window, cx));
        let (shell, own) = (cx.weak_entity(), window.window_handle());
        let intercept = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != own {
                return;
            }
            let press = keys::press(&event.keystroke, cx);
            if let Some(capture) = cx.global::<keys::Capture>().0.clone() {
                capture(&press, window, cx);
                cx.stop_propagation();
                return;
            }
            let handled = shell
                .update(cx, |shell, cx| shell.intercept(&press, window, cx))
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        });
        let mut subscriptions = subscriptions;
        subscriptions.push(intercept);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let collapsed = model.read(cx).store.ui.sidebar_collapsed;
        let mut this = Self {
            model,
            focus,
            sidebar,
            main: Main::Empty,
            beside: None,
            pane_clicked: false,
            route: None,
            language: None,
            drawer,
            resize: None,
            collapsed,
            collapses: 0,
            release_prompt: None,
            problem: None,
            title: instance::title("Verre"),
            palette: None,
            save_placement: None,
            popup: None,
            lightbox: None,
            zoomed: None,
            zoom_wheel: 0.,
            overlays: 0,
            overlay_open: false,
            _subscriptions: subscriptions,
        };
        this.sync(window, cx);
        this
    }

    /// Rebuilds every view after a switch of host, which keeps their state apart.
    fn start_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.close_all_dialogs(cx);
        let model = self.model.clone();
        self.sidebar = cx.new(|cx| SidebarView::new(model.clone(), cx));
        self.drawer = cx.new(|cx| Drawer::new(model.clone(), window, cx));
        self.main = Main::Empty;
        self.beside = None;
        self.route = None;
        self.resize = None;
        self.release_prompt = None;
        self.problem = None;
        self.palette = None;
        self.popup = None;
        self.lightbox = None;
        self.overlay_open = false;
        window.focus(&self.focus, cx);
        // The model is being updated; its new state is read once it is done.
        cx.defer_in(window, |this, window, cx| this.sync(window, cx));
    }

    fn act<T>(
        &self,
        cx: &mut Context<Self>,
        action: impl FnOnce(&mut verre_client::store::Store) -> T,
    ) -> T {
        self.model.update(cx, |model, cx| model.act(cx, action))
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = &self.model.read(cx).store;
        let language = store.language();
        if self.language != Some(language) {
            self.language = Some(language);
            set_component_locale(language);
            // The window's root holds this view, which is being updated.
            window.defer(cx, move |window, cx| {
                theme::style_root(language, window, cx)
            });
        }
        let store = &self.model.read(cx).store;
        let route = store.route.clone();
        let collapsed = store.ui.sidebar_collapsed;
        let prompt = store.detach_prompt.clone();
        let moved = self.route.as_ref() != Some(&route);
        let beside_moved = match (&self.beside, store.beside_route()) {
            (Some(view), Some(route)) => !view.shows(route, cx),
            (view, route) => view.is_some() != route.is_some(),
        };
        if beside_moved && !moved {
            self.show(route.clone(), window, cx);
        }
        if moved {
            // Going anywhere closes the narrow sidebar.
            if self.route.is_some() {
                self.show_overlay(false, cx);
            }
            self.route = Some(route.clone());
            self.show(route, window, cx);
        }
        self.measure(window, cx);
        self.sync_host(moved, window, cx);
        let overlay = self.model.read(cx).sidebar_overlay;
        if overlay != self.overlay_open {
            self.overlay_open = overlay;
            if overlay {
                self.overlays += 1;
                window.focus(&self.focus, cx);
            }
        }
        if collapsed != self.collapsed {
            self.collapsed = collapsed;
            self.collapses += 1;
        }
        if prompt != self.release_prompt {
            self.release_prompt = prompt;
            if let Some(prompt) = self.release_prompt.clone() {
                self.ask_release(prompt, window, cx);
            }
        }
        cx.notify();
    }

    /// The window's title and the screen for a refused host follow the shown host.
    fn sync_host(&mut self, moved: bool, window: &mut Window, cx: &mut Context<Self>) {
        let store = &self.model.read(cx).store;
        let refused = hosts::refused(store).is_some();
        let title = instance::title(&match store.shown_host_name() {
            Some(host) => format!("{host} · Verre"),
            None => "Verre".into(),
        });
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        let appeared = refused && self.problem.is_none();
        if refused != self.problem.is_some() {
            let model = self.model.clone();
            self.problem = refused.then(|| cx.new(|cx| HostProblem::new(model, window, cx)));
        }
        // The page it covers may just have taken the keyboard.
        if let Some(problem) = &self.problem
            && (appeared || moved)
            && !matches!(self.main, Main::Settings(_))
        {
            let code = problem.read(cx).code_focus(cx);
            code.focus(window, cx);
        }
    }

    /// Whether the window has room for the columns side by side, and how wide the page is.
    fn measure(&mut self, window: &Window, cx: &mut Context<Self>) {
        let zoom = self.model.read(cx).store.ui.ui_zoom as f32;
        let viewport = f32::from(window.viewport_size().width) / zoom;
        let narrow = viewport < NARROW_WIDTH;
        if narrow != self.model.read(cx).narrow {
            self.model.update(cx, |model, cx| {
                model.narrow = narrow;
                model.sidebar_overlay = false;
                cx.notify();
            });
        }
        let model = self.model.read(cx);
        let dragged = |panel| {
            let resize = self.resize.filter(|resize| resize.panel == panel);
            resize.map(|resize| if resize.collapse { 0. } else { resize.width })
        };
        let sidebar = if narrow || model.store.ui.sidebar_collapsed {
            0.
        } else {
            dragged(Panel::Sidebar).unwrap_or(model.store.ui.sidebar_width)
        };
        let drawer = self
            .docked_drawer(window, cx)
            .filter(|_| chrome::drawer_shown(model))
            .map_or(0., |_| self.drawer_width(window, cx));
        let page = f64::from(viewport) - sidebar - drawer;
        let fits = page >= 2. * PANE_MIN;
        if fits != model.store.panes_fit() {
            self.act(cx, |store| store.set_panes_fit(fits));
        }
        let split = self.model.read(cx).store.split();
        let width = (if split { page / 2. } else { page }) as f32;
        if width != self.model.read(cx).page_width {
            self.model.update(cx, |model, cx| {
                model.page_width = width;
                cx.notify();
            });
        }
    }

    fn drawer_width(&self, window: &Window, cx: &App) -> f64 {
        self.resize
            .filter(|resize| resize.panel == Panel::Drawer)
            .map_or(self.model.read(cx).store.ui.drawer_width, |resize| {
                resize.width
            })
            .min(self.docked_drawer(window, cx).unwrap_or(DRAWER_MIN))
    }

    fn show_overlay(&mut self, open: bool, cx: &mut Context<Self>) {
        if open != self.model.read(cx).sidebar_overlay {
            self.model.update(cx, |model, cx| {
                model.sidebar_overlay = open;
                cx.notify();
            });
        }
    }

    /// No dialog, menu, palette, picture or drawer is in front of the page.
    fn unobstructed(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !window.has_active_dialog(cx)
            && self.popup.is_none()
            && self.palette.is_none()
            && self.lightbox.is_none()
            && !self.model.read(cx).sidebar_overlay
    }

    /// The sidebar or drawer of a narrow window, over the page and behind the caption buttons.
    fn overlay(&self, side: Panel, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let rem = window.rem_size();
        let viewport = window.viewport_size().width;
        let width = match side {
            Panel::Sidebar => (rem * 20.).min(viewport - rem * 3.),
            Panel::Drawer => (rem * 32.).min(viewport),
        };
        let panel = div()
            .absolute()
            .top_0()
            .bottom_0()
            .w(width)
            .occlude()
            .shadow_lg()
            .map(|d| match side {
                Panel::Sidebar => d
                    .bg(theme::color(cx, "sidebar"))
                    .text_color(theme::color(cx, "sidebarForeground"))
                    .child(self.sidebar.clone()),
                Panel::Drawer => d
                    .bg(theme::color(cx, "background"))
                    .child(self.drawer.clone()),
            });
        let slide = |from_left: bool, duration: u64| {
            (
                Animation::new(Duration::from_millis(duration)).with_easing(ease_out_quint()),
                move |panel: Div, progress: f32| {
                    let offset = width * (progress - 1.);
                    if from_left {
                        panel.left(offset)
                    } else {
                        panel.right(offset)
                    }
                },
            )
        };
        let panel = match side {
            Panel::Sidebar => {
                let (animation, place) = slide(true, 250);
                panel
                    .with_animation(("sidebar-drawer", self.overlays), animation, place)
                    .into_any_element()
            }
            Panel::Drawer => {
                let (animation, place) = slide(false, 220);
                panel
                    .with_animation("right-drawer", animation, place)
                    .into_any_element()
            }
        };
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .id(match side {
                        Panel::Sidebar => "sidebar-backdrop",
                        Panel::Drawer => "drawer-backdrop",
                    })
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(black().opacity(0.4))
                    .on_click(cx.listener(move |this, _, _, cx| match side {
                        Panel::Sidebar => this.show_overlay(false, cx),
                        Panel::Drawer => {
                            this.act(cx, |store| store.close_drawer());
                        }
                    })),
            )
            .child(panel)
            .into_any_element()
    }

    fn show(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        // The views move between the panes as their threads do, keeping where each was read.
        let main = std::mem::replace(&mut self.main, Main::Empty);
        let stays = main.shows(&route, cx);
        let mut views = vec![main];
        views.extend(self.beside.take());
        let clicked = std::mem::take(&mut self.pane_clicked);
        let beside = self.model.read(cx).store.beside_route().cloned();
        self.beside = beside.map(|route| self.view(&route, &mut views, window, cx));
        self.main = self.view(&route, &mut views, window, cx);
        match (&self.main, route) {
            (Main::New(view), Route::New { project, agent }) => {
                view.update(cx, |view, cx| view.set_route(project, agent, window, cx));
            }
            (Main::Settings(view), Route::Settings(section)) if stays => {
                view.update(cx, |view, cx| view.set_section(section, window, cx));
            }
            _ => {}
        }
        match &self.main {
            Main::Empty => window.focus(&self.focus, cx),
            Main::Settings(_) if !stays => window.focus(&self.focus, cx),
            main if !stays && !clicked => main.focus_composer(window, cx),
            _ => {}
        }
    }

    /// The view of a route, taken from those on screen when it is one of them.
    fn view(
        &self,
        route: &Route,
        views: &mut Vec<Main>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Main {
        if let Some(at) = views.iter().position(|view| view.shows(route, cx)) {
            return views.swap_remove(at);
        }
        let model = self.model.clone();
        match route.clone() {
            Route::Empty => Main::Empty,
            Route::Thread(id) => Main::Thread(cx.new(|cx| ThreadView::new(model, id, window, cx))),
            Route::New { project, agent } => {
                Main::New(cx.new(|cx| NewThreadView::new(model, project, agent, window, cx)))
            }
            Route::Settings(section) => {
                Main::Settings(cx.new(|cx| SettingsView::new(model, section, window, cx)))
            }
        }
    }

    /// Applies the palette and records its background, which the WebView shell paints its
    /// window with before the page loads.
    fn apply_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        theme::apply(&self.model, Some(window), cx);
        let model = self.model.read(cx);
        if model.theme_preview.is_some() || model.store.prefs.is_empty() {
            return;
        }
        let background = cx.global::<theme::Colors>().0.get("background").to_hex();
        let saved = model.store.prefs.get("themeBg").and_then(|v| v.as_str());
        if saved != Some(background.as_str()) {
            self.act(cx, |store| {
                store.save_pref("themeBg", background.into(), false)
            });
        }
    }

    /// The paper texture: faint noise tiled over everything, never taking input.
    fn grain(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        if !self.model.read(cx).store.ui.paper_grain {
            return None;
        }
        const TILE: f32 = 160.;
        let size = window.viewport_size();
        let columns = (f32::from(size.width) / TILE).ceil() as usize;
        let rows = (f32::from(size.height) / TILE).ceil() as usize;
        let opacity = if theme::is_dark(cx) { 0.035 } else { 0.028 };
        Some(
            div()
                .absolute()
                .inset_0()
                .overflow_hidden()
                .opacity(opacity)
                .children((0..columns * rows).map(|at| {
                    img("grain.svg")
                        .absolute()
                        .left(px((at % columns) as f32 * TILE))
                        .top(px((at / columns) as f32 * TILE))
                        .size(px(TILE))
                }))
                .into_any_element(),
        )
    }

    fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.main.focus_composer(window, cx);
    }

    fn ask_release(&mut self, prompt: DetachPrompt, window: &mut Window, cx: &mut Context<Self>) {
        let store = &self.model.read(cx).store;
        let agent_id = store
            .threads
            .get(&prompt.thread_id)
            .map(|summary| summary.agent_id.as_str())
            .unwrap_or_default();
        let agent = store
            .agents
            .iter()
            .find(|agent| agent.id == agent_id)
            .map_or(agent_id, |agent| agent.name.as_str());
        let (title, body, release) = match prompt.reason {
            DetachReason::Stuck => (
                "thread.stuckTitle",
                store.tr("thread.stuckBody").to_owned(),
                "thread.stuckConfirm",
            ),
            DetachReason::Final => (
                "thread.releaseFinalTitle",
                store.trv("thread.releaseFinalBody", &[("agent", agent)]),
                "thread.releaseFinalConfirm",
            ),
            DetachReason::Reload(..) => (
                "thread.detachBackgroundTitle",
                store.tr("thread.reloadBackgroundBody").to_owned(),
                "thread.reloadBackgroundConfirm",
            ),
            DetachReason::Background(message) => (
                "thread.detachBackgroundTitle",
                format!("{message} {}", store.tr("thread.detachBackgroundBody")),
                "thread.detachBackgroundConfirm",
            ),
            DetachReason::Settings { message, .. } => (
                "settings.stopActiveTitle",
                message,
                "settings.stopActiveConfirm",
            ),
        };
        let title = store.trv(title, &[("agent", agent)]);
        let cancel = store.tr("common.cancel");
        let release = store.tr(release);
        let model = self.model.clone();
        let closed = self.model.clone();
        dialogs::confirm_closing(
            title,
            body,
            cancel,
            release,
            true,
            window,
            cx,
            move |_, cx| {
                model.update(cx, |model, cx| {
                    model.act(cx, |store| store.confirm_detach_prompt())
                });
            },
            move |cx| {
                closed.update(cx, |model, cx| {
                    model.act(cx, |store| store.dismiss_detach_prompt())
                });
            },
        );
    }

    // --- actions --------------------------------------------------------------------------------

    fn new_thread(&mut self, cx: &mut Context<Self>) {
        let store = &self.model.read(cx).store;
        let cwd = store
            .route
            .thread()
            .and_then(|id| {
                store
                    .open
                    .get(id)
                    .map(|open| &open.summary)
                    .or_else(|| store.threads.get(id))
            })
            .and_then(|summary| summary.cwd.as_deref())
            .filter(|cwd| !cwd.trim().is_empty());
        let project = cwd.and_then(|cwd| {
            let known = store
                .projects
                .iter()
                .find(|project| path_key(&project.path) == path_key(cwd));
            let usable = known.is_none_or(|project| project.exists)
                && !is_quick_chat_folder(cwd, &store.projects, store.app.as_ref())
                && !is_scratch_or_temp(cwd);
            usable.then(|| known.map_or_else(|| cwd.to_owned(), |project| project.path.clone()))
        });
        self.act(cx, |store| {
            store.navigate(
                Route::New {
                    project,
                    agent: None,
                },
                false,
            )
        });
    }

    fn stop_turn(&mut self, cx: &mut Context<Self>) -> bool {
        let store = &self.model.read(cx).store;
        let running = store.route.thread().and_then(|id| {
            let summary = store
                .open
                .get(id)
                .map(|open| &open.summary)
                .or_else(|| store.threads.get(id))?;
            thread_state::is_busy(summary.status).then(|| id.to_owned())
        });
        let Some(id) = running else {
            return false;
        };
        self.act(cx, |store| store.interrupt(&id));
        true
    }

    // --- keys -----------------------------------------------------------------------------------

    /// Modified shortcuts run before text fields see the key, as a web page's handler overrides
    /// the field's own.
    /// The microphone of the message box on screen.
    fn voice(&self, cx: &App) -> Option<Entity<VoiceControl>> {
        match &self.main {
            Main::Thread(view) => view.read(cx).voice(cx),
            Main::New(view) => view.read(cx).voice(cx),
            _ => None,
        }
    }

    /// Escape and the hold shortcut of voice input come before everything else.
    fn voice_key(&mut self, press: &Press, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(voice) = self.voice(cx) else {
            return false;
        };
        let quiet = !window.has_active_dialog(cx);
        if press.is_bare() && !press.shift && press.key == "escape" && quiet {
            return voice.update(cx, |voice, cx| voice.escape(window, cx));
        }
        if !voice.read(cx).is_shortcut(press, cx) {
            return false;
        }
        // Never typed into the box, even while something covers it.
        if quiet && self.palette.is_none() && self.popup.is_none() && self.lightbox.is_none() {
            voice.update(cx, |voice, cx| voice.shortcut_down(window, cx));
        }
        true
    }

    fn intercept(&mut self, press: &Press, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.voice_key(press, window, cx) {
            return true;
        }
        // Tab goes into the quote bar first, before the focus ring would move past it.
        if press.is_bare()
            && !press.shift
            && press.key == "tab"
            && let Some(timeline) = self.quote_bar(window, cx)
            && !timeline.read(cx).quote_bar_focused(window, cx)
        {
            timeline.update(cx, |timeline, cx| timeline.focus_quote_bar(window, cx));
            return true;
        }
        if press.is_bare()
            && press.key == "escape"
            && self.model.read(cx).sidebar_overlay
            && self.popup.is_none()
            && !window.has_active_dialog(cx)
        {
            self.show_overlay(false, cx);
            return true;
        }
        if press.is_bare() {
            return false;
        }
        let quiet = !window.has_active_dialog(cx) && self.lightbox.is_none();
        if press.primary && !press.alt && !press.ctrl {
            match press.key.as_str() {
                "=" | "+" => self.zoom(Some(0.1), cx),
                "-" => self.zoom(Some(-0.1), cx),
                "0" if !press.shift => self.zoom(None, cx),
                "," if !press.shift && quiet => self.open_settings(cx),
                _ => return self.command(press, quiet, window, cx),
            }
            return true;
        }
        if press.alt
            && !press.primary
            && !press.ctrl
            && !press.shift
            && quiet
            && let [digit @ b'1'..=b'9'] = press.key.as_bytes()
        {
            let index = usize::from(digit - b'1');
            self.act(cx, |store| store.jump_to_active(index));
            return true;
        }
        self.command(press, quiet, window, cx)
    }

    fn open_lightbox(&mut self, picture: Picture, window: &mut Window, cx: &mut Context<Self>) {
        // A second picture replaces the first, and closing still returns to where it began.
        let previous = match &self.lightbox {
            Some(open) => open.previous.clone(),
            None => window.focused(cx),
        };
        let model = self.model.clone();
        let view = cx.new(|cx| Lightbox::new(model, picture, cx));
        view.focus_handle(cx).focus(window, cx);
        let dismiss = cx.subscribe_in(&view, window, |this, _, _: &DismissEvent, window, cx| {
            if let Some(closed) = this.lightbox.take()
                && let Some(previous) = closed.previous
            {
                previous.focus(window, cx);
            }
            cx.notify();
        });
        self.lightbox = Some(OpenLightbox {
            view,
            previous,
            _dismiss: dismiss,
        });
        cx.notify();
    }

    fn bound(&self, press: &Press, cx: &App) -> Option<Command> {
        let overrides = &self.model.read(cx).store.ui.keybindings;
        COMMANDS
            .into_iter()
            .find(|command| press.matches(keyboard::binding(overrides, *command)))
    }

    /// Bare keys reach the app only after the focused view passed them on.
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.scroll_last_timeline(event, window, cx) {
            cx.stop_propagation();
            return;
        }
        let press = keys::press(&event.keystroke, cx);
        if !press.is_bare() {
            return;
        }
        if press.key == "f6" && self.use_other_pane(window, cx) {
            cx.stop_propagation();
            return;
        }
        let contexts = window.context_stack();
        let typing = contexts.iter().any(|context| context.contains("Input"));
        let composing = contexts.iter().any(|context| context.contains("Composer"));
        let quiet = !window.has_active_dialog(cx);
        if press.key == "escape"
            && let Some(timeline) = self.quote_bar(window, cx)
        {
            timeline.update(cx, |timeline, cx| timeline.clear_selection(cx));
            cx.stop_propagation();
            return;
        }
        let handled = match self.bound(&press, cx) {
            // A bare stop key belongs to the message box.
            Some(Command::Stop) => composing && quiet && self.stop_turn(cx),
            Some(_) if !typing => self.command(&press, quiet, window, cx),
            _ => false,
        };
        let close =
            !handled && press.key == "escape" && quiet && chrome::drawer_shown(self.model.read(cx));
        if close {
            self.act(cx, |store| store.close_drawer());
        }
        if handled || close {
            cx.stop_propagation();
        }
    }

    /// Runs the command bound to `press`; false leaves the key to whoever else wants it.
    fn command(
        &mut self,
        press: &Press,
        quiet: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(command) = self.bound(press, cx) else {
            return false;
        };
        let thread = self.model.read(cx).store.route.thread().is_some();
        match command {
            Command::Palette => self.toggle_palette(window, cx),
            Command::Sidebar => app::toggle_sidebar(&self.model, cx),
            Command::Find if self.palette.is_none() => return self.open_find(window, cx),
            Command::QuoteSelection if quiet => return self.quote_selection(window, cx),
            Command::PreviousTurn if quiet => return self.step_turn(-1, window, cx),
            Command::NextTurn if quiet => return self.step_turn(1, window, cx),
            Command::NewThread => self.new_thread(cx),
            Command::Changes if thread => {
                self.act(cx, |store| store.toggle_drawer(RightDrawer::Changes))
            }
            Command::RawLog if thread => {
                self.act(cx, |store| store.toggle_drawer(RightDrawer::Raw))
            }
            Command::PreviousThread if quiet => self.act(cx, |store| store.cycle_thread(-1)),
            Command::NextThread if quiet => self.act(cx, |store| store.cycle_thread(1)),
            Command::NextWaiting => self.act(cx, |store| store.open_next_waiting()),
            Command::NavBack if quiet => {
                self.act(cx, |store| store.go_back());
            }
            Command::NavForward if quiet => {
                self.act(cx, |store| store.go_forward());
            }
            Command::FocusComposer if quiet => self.focus_composer(window, cx),
            Command::Stop if thread && quiet => return self.stop_turn(cx),
            _ => return false,
        }
        true
    }

    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Main::Thread(view) = &self.main else {
            return false;
        };
        let timeline = view.read(cx).timeline.clone();
        timeline.update(cx, |timeline, cx| timeline.open_find(window, cx));
        true
    }

    fn quote_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Main::Thread(view) = &self.main else {
            return false;
        };
        let timeline = view.read(cx).timeline.clone();
        timeline.update(cx, |timeline, cx| timeline.quote_selection(window, cx))
    }

    /// The timeline whose quote bar is showing, outside a text field and with no dialog up.
    fn quote_bar(&self, window: &mut Window, cx: &mut App) -> Option<Entity<TimelineView>> {
        let Main::Thread(view) = &self.main else {
            return None;
        };
        let typing = window
            .context_stack()
            .iter()
            .any(|context| context.contains("Input"));
        if typing || window.has_active_dialog(cx) {
            return None;
        }
        let timeline = view.read(cx).timeline.clone();
        timeline.read(cx).quote_bar_shown().then_some(timeline)
    }

    /// Scroll keys while nothing else has the focus go to the last touched conversation.
    fn scroll_last_timeline(
        &self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(step) = timeline_scroll::step(&event.keystroke) else {
            return false;
        };
        let idle = window
            .focused(cx)
            .is_none_or(|focused| focused == self.focus);
        if !idle
            || window.has_active_dialog(cx)
            || self.palette.is_some()
            || self.popup.is_some()
            || self.lightbox.is_some()
        {
            return false;
        }
        let Main::Thread(view) = &self.main else {
            return false;
        };
        let timeline = cx
            .try_global::<Touched>()
            .and_then(|touched| touched.0.as_ref()?.upgrade())
            .unwrap_or_else(|| view.read(cx).timeline.clone());
        timeline.update(cx, |timeline, cx| timeline.scroll_step(step, cx));
        true
    }

    fn step_turn(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Main::Thread(view) = &self.main else {
            return false;
        };
        let timeline = view.read(cx).timeline.clone();
        timeline.update(cx, |timeline, cx| timeline.step_turn(delta, window, cx));
        true
    }

    fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((palette, _)) = self.palette.take() {
            palette.update(cx, |palette, cx| palette.close(window, cx));
            return;
        }
        let palette = PaletteView::open(self.model.clone(), window, cx);
        let closed = cx.subscribe(&palette, |this, _, _: &PaletteClosed, _| {
            this.palette = None
        });
        self.palette = Some((palette, closed));
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.act(cx, |store| {
            store.navigate(Route::Settings(SettingsSection::General), false)
        });
    }

    fn zoom(&mut self, step: Option<f64>, cx: &mut Context<Self>) {
        let next = step.map_or(1.0, |step| {
            clamp_zoom(self.model.read(cx).store.ui.ui_zoom + step)
        });
        self.act(cx, |store| store.save_pref("uiZoom", next.into(), false));
        self.zoomed = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ZOOM_SHOWN).await;
            let _ = this.update(cx, |this, cx| {
                this.zoomed = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Ctrl and the wheel, or ⌘ on macOS, zoom as in a browser. A picture filling the window has a
    /// zoom of its own.
    fn zoom_wheel(&mut self, delta: ScrollDelta, cx: &mut Context<Self>) -> bool {
        if self.lightbox.is_some() {
            return false;
        }
        let moved = match delta {
            ScrollDelta::Pixels(moved) => f32::from(moved.y),
            ScrollDelta::Lines(moved) | ScrollDelta::Pages(moved) => {
                moved.y.clamp(-1., 1.) * ZOOM_NOTCH
            }
        };
        if moved * self.zoom_wheel < 0. {
            self.zoom_wheel = 0.;
        }
        self.zoom_wheel += moved;
        if self.zoom_wheel.abs() >= ZOOM_NOTCH {
            let step = if self.zoom_wheel > 0. { 0.1 } else { -0.1 };
            self.zoom_wheel = 0.;
            self.zoom(Some(step), cx);
        }
        true
    }

    /// Hears the wheel before anything that scrolls.
    fn zoom_listener(&self, cx: &Context<Self>) -> impl IntoElement {
        let shell = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || !event.modifiers.secondary(cx) {
                        return;
                    }
                    let taken = shell.update(cx, |shell, cx| shell.zoom_wheel(event.delta, cx));
                    if taken.unwrap_or(false) {
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    fn zoom_level(&self, cx: &App) -> Option<AnyElement> {
        self.zoomed.as_ref()?;
        let percent = (self.model.read(cx).store.ui.ui_zoom * 100.).round();
        let level = div()
            .id("zoom-level")
            .role(Role::Status)
            .aria_label(SharedString::from(format!("{percent}%")))
            .px(dp(12.))
            .py(dp(6.))
            .rounded_full()
            .border_1()
            .border_color(theme::color(cx, "border"))
            .bg(theme::color(cx, "popover"))
            .shadow_lg()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .child(format!("{percent}%"));
        Some(
            div()
                .absolute()
                .top(dp(chrome::TOPBAR + 8.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(level)
                .into_any_element(),
        )
    }

    // --- panes ----------------------------------------------------------------------------------

    fn use_other_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.model.read(cx).store.split() || !self.unobstructed(window, cx) {
            return false;
        }
        self.act(cx, |store| store.use_other_pane());
        true
    }

    /// A press in the pane not in use makes it the one in use, its message box ready to type in,
    /// before what was pressed gets to act.
    fn press_beside(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = &self.beside {
            view.focus_composer(window, cx);
            self.pane_clicked = true;
            self.act(cx, |store| store.use_other_pane());
        }
    }

    /// One of two threads side by side.
    fn pane(&self, view: AnyElement, right: bool, in_use: bool, cx: &mut Context<Self>) -> Div {
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(right, |d| {
                d.border_l_1().border_color(theme::color(cx, "border"))
            })
            .child(view)
            .when(!in_use, |d| {
                d.on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                    this.act(cx, |store| store.use_other_pane());
                    this.drop_files(paths, cx);
                }))
                // On top, as the header's buttons block what is under them.
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .capture_any_mouse_down(cx.listener(Self::press_beside)),
                )
            })
    }

    fn drop_files(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        let paths = paths.paths().to_vec();
        self.model
            .update(cx, |_, cx| cx.emit(ModelEvent::Drop(paths)));
    }

    // --- resizing -------------------------------------------------------------------------------

    fn start_resize(&mut self, panel: Panel, width: f64, event: &MouseDownEvent) {
        self.resize = Some(Resize {
            panel,
            from_x: event.position.x,
            from: width,
            width,
            collapse: false,
        });
    }

    fn resize(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let zoom = self.model.read(cx).store.ui.ui_zoom;
        let max_drawer = self.docked_drawer(window, cx).unwrap_or(DRAWER_MIN);
        let Some(resize) = &mut self.resize else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.finish_resize(cx);
            return;
        }
        let delta = f64::from(f32::from(event.position.x - resize.from_x)) / zoom;
        match resize.panel {
            Panel::Sidebar => {
                let raw = resize.from + delta;
                resize.collapse = raw < SIDEBAR_MIN - 48.0;
                if !resize.collapse {
                    resize.width = clamp_sidebar_width(raw);
                }
            }
            Panel::Drawer => {
                resize.width = clamp_drawer_width(resize.from - delta).min(max_drawer);
            }
        }
        self.measure(window, cx);
        cx.notify();
    }

    fn finish_resize(&mut self, cx: &mut Context<Self>) {
        let Some(resize) = self.resize.take() else {
            return;
        };
        match resize.panel {
            Panel::Sidebar if resize.collapse => self.act(cx, |store| {
                store.save_pref("sidebarCollapsed", true.into(), false)
            }),
            Panel::Sidebar => self.act(cx, |store| {
                store.save_pref("sidebarWidth", resize.width.into(), false)
            }),
            Panel::Drawer => self.act(cx, |store| {
                store.save_pref("drawerWidth", resize.width.into(), false)
            }),
        }
        cx.notify();
    }

    /// The widest the drawer may be beside the page, or `None` when it has to cover it.
    fn docked_drawer(&self, window: &Window, cx: &App) -> Option<f64> {
        let model = self.model.read(cx);
        let ui = &model.store.ui;
        let viewport = f64::from(f32::from(window.viewport_size().width)) / ui.ui_zoom;
        let sidebar = if ui.sidebar_collapsed {
            0.
        } else {
            ui.sidebar_width
        };
        (!model.narrow)
            .then(|| docked_drawer(viewport, sidebar))
            .flatten()
    }

    fn handle(&self, panel: Panel, width: f64, cx: &mut Context<Self>) -> Stateful<Div> {
        let ring = theme::color(cx, "ring");
        let dragging = self.resize.is_some_and(|resize| resize.panel == panel);
        div()
            .id(match panel {
                Panel::Sidebar => "resize-sidebar",
                Panel::Drawer => "resize-drawer",
            })
            .absolute()
            .top_0()
            .bottom_0()
            .w(dp(6.))
            .cursor(CursorStyle::ResizeLeftRight)
            .occlude()
            .hover(move |style| style.bg(ring.opacity(0.4)))
            .when(dragging, |d| d.bg(ring.opacity(0.5)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        let (key, value) = match panel {
                            Panel::Sidebar => ("sidebarWidth", SIDEBAR_DEFAULT),
                            Panel::Drawer => ("drawerWidth", DRAWER_DEFAULT),
                        };
                        this.act(cx, |store| store.save_pref(key, value.into(), false));
                        return;
                    }
                    this.start_resize(panel, width, event);
                    cx.notify();
                }),
            )
    }

    // --- layout ---------------------------------------------------------------------------------

    fn sidebar_column(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let preview = self.resize.filter(|resize| resize.panel == Panel::Sidebar);
        let width = preview.map_or(store.ui.sidebar_width, |resize| resize.width) as f32;
        let collapsed = self.collapsed || preview.is_some_and(|resize| resize.collapse);
        let target = if collapsed { 0. } else { width };
        let animating = self.collapses > 0 && preview.is_none();
        // Drawn while it is open or still sliding shut; after that its controls must not be
        // reachable by Tab or a screen reader.
        let sidebar = self.sidebar.clone();
        let content = move |column: Div, progress: f32| {
            column.when(target > 0. || progress < 1., |d| {
                d.child(div().h_full().w(dp(width)).child(sidebar.clone()))
            })
        };
        let column = div()
            .h_full()
            .flex_none()
            .overflow_hidden()
            .bg(theme::color(cx, "sidebar"))
            .text_color(theme::color(cx, "sidebarForeground"))
            .border_color(theme::color(cx, "sidebarBorder"))
            .when(target > 0., |d| d.border_r_1());
        let column = if animating {
            let from = if collapsed { width } else { 0. };
            column
                .with_animation(
                    ("sidebar-collapse", self.collapses),
                    Animation::new(Duration::from_millis(200)).with_easing(ease_out_quint()),
                    move |column, progress| {
                        content(column.w(dp(from + (target - from) * progress)), progress)
                    },
                )
                .into_any_element()
        } else {
            content(column.w(dp(target)), 1.).into_any_element()
        };
        div()
            .relative()
            .h_full()
            .flex_none()
            .child(column)
            .when(!self.collapsed, |d| {
                d.child(
                    self.handle(Panel::Sidebar, f64::from(width), cx)
                        .right(dp(-2.)),
                )
            })
            .into_any_element()
    }

    fn drawer_column(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let width = self.drawer_width(window, cx);
        div()
            .relative()
            .h_full()
            .flex_none()
            .w(dp(width as f32))
            .border_l_1()
            .border_color(theme::color(cx, "border"))
            .bg(theme::color(cx, "background"))
            .child(self.drawer.clone())
            .child(self.handle(Panel::Drawer, width, cx).left(dp(-2.)))
            .into_any_element()
    }

    /// A header holding only the drag region and, when collapsed, the sidebar button.
    fn bare_header(&self, window: &Window, cx: &App) -> Div {
        let model = self.model.read(cx);
        chrome::drag_region(
            div()
                .h(dp(chrome::TOPBAR))
                .flex_none()
                .flex()
                .items_center()
                .pl(dp(8. + chrome::start_inset(model, window)))
                .pr(dp(chrome::end_inset(chrome::Slot::Main, model))),
        )
        .children(chrome::expand_button(&self.model, cx))
    }

    fn start_page(&self, window: &Window, cx: &App) -> AnyElement {
        let store = &self.model.read(cx).store;
        let muted = theme::color(cx, "mutedForeground");
        let title = store.tr("empty.title");
        let new_thread = store.tr("sidebar.newThread");
        let search = store.tr("sidebar.search");
        let shortcut = keys::label(self.model.read(cx), Command::Palette);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.bare_header(window, cx))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(dp(16.))
                    .pb(dp(chrome::TOPBAR))
                    .child(
                        svg()
                            .path("verre.svg")
                            .size(dp(40.))
                            .text_color(muted.opacity(0.6)),
                    )
                    .child(div().text_sm().text_color(muted).child(title))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(dp(8.))
                            .child(
                                Button::new("start-new")
                                    .primary()
                                    .label(new_thread)
                                    .icon(widgets::lucide("square-pen"))
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(Box::new(app::NewThread), cx)
                                    }),
                            )
                            .child(
                                Button::new("start-search")
                                    .ghost()
                                    .label(format!("{search}  {shortcut}"))
                                    .icon(widgets::lucide("search"))
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(Box::new(app::OpenPalette), cx)
                                    }),
                            ),
                    ),
            )
            .into_any_element()
    }

    // --- overlays -------------------------------------------------------------------------------

    fn toasts(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = &self.model.read(cx).store;
        if store.toasts.is_empty() {
            return None;
        }
        let undo_label = store.tr("common.undo");
        let retry_label = store.tr("common.retry");
        let open_label = store.tr("thread.forkOpen");
        let toasts: Vec<_> = store
            .toasts
            .iter()
            .map(|toast| {
                (
                    toast.id,
                    toast.kind,
                    toast.text.clone(),
                    toast.undo.as_ref().map(|undo| match undo {
                        Undo::RetryArchive { .. } => retry_label,
                        Undo::OpenBranch(_) => open_label,
                        Undo::Copy { label, .. } => store.tr(label),
                        _ => undo_label,
                    }),
                )
            })
            .collect();
        let items = toasts.into_iter().map(|(id, kind, text, undo)| {
            let (icon, role) = match kind {
                ToastKind::Error => ("circle-alert", "error"),
                ToastKind::Success => ("circle-check", "success"),
                ToastKind::Info => ("info", "info"),
            };
            // The web's `shadow-xl`, a shade softer.
            let lift = |y: f32, blur: f32, spread: f32| BoxShadow {
                color: hsla(0., 0., 0., 0.15),
                offset: point(px(0.), px(y)),
                blur_radius: px(blur),
                spread_radius: px(spread),
                inset: false,
            };
            div()
                .id(("toast", id))
                .occlude()
                .flex()
                // The icons sit on the first line, however long the notice.
                .items_start()
                .gap(dp(8.))
                .max_w(dp(384.))
                .pl(dp(14.))
                .pr(dp(10.))
                .py(dp(12.))
                .rounded(dp(8.))
                .border_1()
                .border_color(theme::color(cx, "foreground").opacity(0.1))
                .bg(theme::color(cx, "popover"))
                .shadow(vec![lift(20., 25., -5.), lift(8., 10., -6.)])
                .text_sm()
                .child(
                    div()
                        .pt(dp(2.))
                        .child(widgets::icon(icon, 16., theme::color(cx, role))),
                )
                .child(div().flex_1().min_w_0().child(text))
                .when_some(undo, |d, label| {
                    d.child(
                        Button::new(("undo", id))
                            .ghost()
                            .xsmall()
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.act(cx, |store| store.undo(id))
                            })),
                    )
                })
                .child(
                    widgets::icon_button(("dismiss", id), "x", "", cx)
                        .size(dp(20.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.act(cx, |store| store.dismiss_toast(id))
                        })),
                )
        });
        Some(
            div()
                .absolute()
                // Top right below the header, as in T3 Code, so a notice never covers send
                // or stop.
                .top(dp(chrome::TOPBAR + 8.))
                .right(dp(16.))
                .flex()
                .flex_col()
                .items_end()
                .gap(dp(8.))
                .children(items)
                .into_any_element(),
        )
    }

    fn connection_banner(&self, cx: &App) -> Option<AnyElement> {
        let store = &self.model.read(cx).store;
        if store.connection == Status::Open || hosts::refused(store).is_some() {
            return None;
        }
        let status = match store.shown_host_name() {
            Some(host) => {
                let key = if store.host_check().is_some() || store.threads_loaded {
                    "host.unreachable"
                } else {
                    "host.connecting"
                };
                store.trv(key, &[("host", host)])
            }
            None if store.threads_loaded => store.tr("conn.lost").to_owned(),
            None => store.tr("conn.connecting").to_owned(),
        };
        let back = store.host.is_some().then(|| {
            let model = self.model.clone();
            Button::new("banner-back")
                .ghost()
                .xsmall()
                .label(store.tr("host.back"))
                .on_click(move |_, _, cx| {
                    model.update(cx, |model, cx| {
                        model.act(cx, |store| store.switch_host(None, None))
                    });
                })
        });
        Some(
            div()
                .absolute()
                .top(dp(12.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(dp(8.))
                        .px(dp(12.))
                        .py(dp(6.))
                        .rounded_full()
                        .border_1()
                        .border_color(theme::color(cx, "border"))
                        .bg(theme::color(cx, "popover"))
                        .shadow_lg()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .child(widgets::icon(
                            "wifi-off",
                            14.,
                            theme::color(cx, "warningForeground"),
                        ))
                        .child(status)
                        .children(back),
                )
                .into_any_element(),
        )
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let show_drawer = chrome::drawer_shown(self.model.read(cx));
        let narrow = self.model.read(cx).narrow;
        let sidebar = (!narrow).then(|| self.sidebar_column(cx));
        let covers = self.docked_drawer(window, cx).is_none();
        if covers != self.model.read(cx).drawer_covers {
            let model = self.model.clone();
            cx.defer(move |cx| {
                model.update(cx, |model, cx| {
                    model.drawer_covers = covers;
                    cx.notify();
                })
            });
        }
        let drawer = (show_drawer && !covers).then(|| self.drawer_column(window, cx));
        let mut overlays = Vec::new();
        if covers && show_drawer {
            overlays.push(self.overlay(Panel::Drawer, window, cx));
        }
        if narrow && self.model.read(cx).sidebar_overlay {
            overlays.push(self.overlay(Panel::Sidebar, window, cx));
        }
        let main = match self.main.element() {
            Some(main) => main,
            None => self.start_page(window, cx),
        };
        let main = match &self.problem {
            Some(problem) if !matches!(self.main, Main::Settings(_)) => {
                problem.clone().into_any_element()
            }
            _ => main,
        };
        let beside = self
            .model
            .read(cx)
            .store
            .pane_in_use()
            .filter(|_| self.problem.is_none())
            .zip(self.beside.as_ref().and_then(Main::element));
        let zoom_level = self.zoom_level(cx);
        let toasts = self.toasts(cx);
        let banner = self.connection_banner(cx);
        let grain = self.grain(window, cx);
        div()
            .size_full()
            .relative()
            .flex()
            .bg(theme::color(cx, "background"))
            .text_color(theme::color(cx, "foreground"))
            .key_context("Verre")
            .track_focus(&self.focus)
            .child(self.zoom_listener(cx))
            .child(super::wheel::as_webview())
            .on_action(cx.listener(|this, _: &app::NewThread, _, cx| this.new_thread(cx)))
            .on_action(
                cx.listener(|this, _: &app::OpenPalette, window, cx| {
                    this.toggle_palette(window, cx)
                }),
            )
            .on_key_down(cx.listener(Self::key_down))
            // A held voice shortcut ends when any of its keys comes up.
            .capture_key_up(cx.listener(|this, event: &KeyUpEvent, window, cx| {
                if let Some(voice) = this.voice(cx) {
                    let key = keys::press(&event.keystroke, cx).key;
                    voice.update(cx, |voice, cx| voice.key_up(&key, window, cx));
                }
            }))
            .on_modifiers_changed(
                cx.listener(|this, event: &ModifiersChangedEvent, window, cx| {
                    if let Some(voice) = this.voice(cx) {
                        let held = keys::held(&event.modifiers);
                        voice.update(cx, |voice, cx| voice.modifiers(&held, window, cx));
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, window, cx| {
                    if this.unobstructed(window, cx) {
                        this.act(cx, |store| store.go_back());
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, window, cx| {
                    if this.unobstructed(window, cx) {
                        this.act(cx, |store| store.go_forward());
                    }
                }),
            )
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| this.drop_files(paths, cx)))
            .on_mouse_move(cx.listener(Self::resize))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_resize(cx)),
            )
            .children(sidebar)
            .child(match beside {
                None => div().flex_1().min_w_0().h_full().child(main),
                Some((pane, beside)) => {
                    let page = self.pane(main, pane.right, true, cx);
                    let beside = self.pane(beside, !pane.right, false, cx);
                    let (left, right) = if pane.right {
                        (beside, page)
                    } else {
                        (page, beside)
                    };
                    let panes = div().flex_1().min_w_0().h_full().flex();
                    panes.child(left).child(right)
                }
            })
            .children(drawer)
            .children(overlays)
            .children(chrome::caption_buttons(self.model.read(cx), window, cx))
            .children(banner.map(|banner| deferred(banner).with_priority(2)))
            .children(zoom_level.map(|level| deferred(level).with_priority(3)))
            .children(toasts.map(|toasts| deferred(toasts).with_priority(3)))
            .children(grain.map(|grain| deferred(grain).with_priority(4)))
            .children(self.popup.as_ref().map(Popup::element))
            .children(
                self.lightbox
                    .as_ref()
                    .map(|open| deferred(open.view.clone()).with_priority(6)),
            )
    }
}

/// The component library's own strings, in the app's language where it has them.
fn set_component_locale(language: &str) {
    let locale = match language {
        "zh" => "zh-CN",
        "zh-Hant" => "zh-TW",
        "pt" => "pt-BR",
        other => other,
    };
    if *gpui_kit::component::locale() != *locale {
        gpui_kit::component::set_locale(locale);
    }
}

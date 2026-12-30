//! The windows and views of the app.

mod actions;
mod chart;
mod chrome;
mod code;
mod composer;
mod dialogs;
mod drawer;
mod export;
mod find;
mod folders;
mod history;
mod hosts;
mod keys;
mod lightbox;
mod markdown;
mod motion;
mod new_thread;
mod palette;
mod picker;
mod popup;
mod project_menu;
mod requests;
mod rich;
mod rows;
mod settings;
mod shell;
mod sidebar;
mod sign_in;
mod table_copy;
mod thread;
mod timeline;
mod timeline_find;
mod timeline_jump;
mod timeline_quote;
mod timeline_scroll;
mod timeline_select;
mod timeline_turns;
mod turn_footer;
mod usage;
mod voice;
mod wheel;
mod widgets;

use std::sync::Arc;

use gpui_kit::*;
use verre_client::{i18n, prefs};

use crate::{backend::Backend, desktop, instance, model::Model, placement, theme};

pub use lightbox::Picture;
pub use shell::ask_quit;

/// The window's frame: no system title bar on Windows and macOS, the system one on Linux.
fn window_options(restore: &placement::Restore, show: bool) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(restore.bounds),
        display_id: restore.display,
        show,
        focus: show,
        titlebar: Some(TitlebarOptions {
            title: Some(instance::title(instance::PRODUCT).into()),
            appears_transparent: !cfg!(target_os = "linux"),
            traffic_light_position: Some(point(px(16.), px(17.))),
        }),
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        window_decorations: cfg!(target_os = "linux").then_some(WindowDecorations::Server),
        window_min_size: Some(size(px(900.), px(600.))),
        app_id: Some(instance::APP_ID.into()),
        ..Default::default()
    }
}

pub fn open_main_window(
    backend: Arc<Backend>,
    hidden: bool,
    mut launches: crate::single::Launches,
    mut updating: tokio::sync::mpsc::UnboundedReceiver<()>,
    cx: &mut App,
) {
    cx.set_global(keys::Capture::default());
    let model = cx.new(|cx| Model::new(backend.clone(), !hidden, cx));
    let system_dark = matches!(
        cx.window_appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    model.update(cx, |model, _| model.system_dark = system_dark);
    theme::apply(&model, None, cx);
    // On the app rather than a view: closing the window releases its views before the app quits.
    let quitting = model.clone();
    cx.on_app_quit(move |cx| {
        quitting.update(cx, |model, cx| {
            model.act(cx, |store| store.flush_for_exit());
            model.backend.shutdown();
        });
        async {}
    })
    .detach();
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    // Before the window: notifications need the app's identity set first.
    desktop::install(model.clone(), backend.core.clone(), cx);
    let restore = placement::restore(&backend.core, cx);
    let options = window_options(&restore, !hidden);
    desktop::set_on_screen(!hidden);
    // A downloaded update takes over once this process is gone.
    cx.spawn(async move |cx| {
        if updating.recv().await.is_some() {
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
    let opened = gpui_kit::open_window(options, cx, move |window, cx| {
        restore.apply(window);
        theme::apply(&model, Some(window), cx);
        cx.new(|cx| shell::Shell::new(model.clone(), window, cx))
    });
    cx.spawn(async move |cx| {
        let window = match opened.await {
            Ok((window, _)) => window,
            Err(error) => {
                eprintln!("Could not open the window: {error:#}");
                cx.update(|cx| cx.quit());
                return;
            }
        };
        // GPUI maps every window on Linux, so a start that should be hidden minimizes instead.
        if hidden && cfg!(target_os = "linux") {
            let _ = window.update(cx, |_, window, _| window.minimize_window());
        }
        let _ = window.update(cx, |_, window, cx| theme::style_root(window, cx));
        desktop::attach(window, cx);
        // A later launch brings the window forward, unless it was the login entry.
        while let Some(args) = launches.recv().await {
            if !args.iter().any(|arg| arg == crate::autostart::LOGIN_ARG) {
                cx.update(desktop::restore);
            }
        }
    })
    .detach();
}

struct StartupError {
    title: &'static str,
    detail: String,
    /// The data folder, the word for opening it, and the word for trying again.
    folder: Option<std::path::PathBuf>,
    open: &'static str,
    retry: &'static str,
}

impl Render for StartupError {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::{
            ActiveTheme as _,
            button::{Button, ButtonVariants as _},
        };
        let theme = cx.theme();
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .p(px(24.))
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.title),
            )
            .child(
                div()
                    .max_w(px(560.))
                    .text_sm()
                    .whitespace_normal()
                    .text_color(theme.muted_foreground)
                    .child(self.detail.clone()),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .children(self.folder.clone().map(|folder| {
                        Button::new("open-data-folder")
                            .outline()
                            .label(self.open)
                            .on_click(move |_, _, cx| cx.open_with_system(&folder))
                    }))
                    .child(
                        Button::new("start-again")
                            .primary()
                            .label(self.retry)
                            .on_click(|_, _, cx| cx.restart()),
                    ),
            )
    }
}

/// The language chosen in Verre, else the system's, read without a running core.
fn error_language() -> &'static str {
    let saved = verre_core::home::Home::default_root()
        .and_then(|root| std::fs::read(root.join("state.json")).ok())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|state| {
            state
                .pointer("/prefs/local/language")
                .and_then(|value| value.as_str().map(str::to_owned))
        });
    let system: Vec<String> = sys_locale::get_locales().collect();
    prefs::resolved_language(saved.as_deref().unwrap_or("system"), &system)
}

/// Says why the core could not start; closing the window quits.
pub fn startup_error(error: String) {
    eprintln!("{error}");
    let word = |key| i18n::lookup(error_language(), key);
    let title = word("native.startFailed");
    let (open, retry) = (word("native.openDataFolder"), word("common.retry"));
    let folder = verre_core::home::Home::default_root().filter(|root| root.is_dir());
    gpui_kit::application()
        .with_assets(crate::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(640.), px(320.)),
                    cx,
                ))),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |_, cx| {
                cx.new(|_| StartupError {
                    title,
                    detail: error,
                    folder,
                    open,
                    retry,
                })
            })
            .detach();
        });
}

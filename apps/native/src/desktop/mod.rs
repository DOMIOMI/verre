//! What ties the app to the desktop: the tray and hiding to it, and alert sounds.

pub mod chime;
mod tray;
mod window;

use gpui_kit::*;
use tokio::sync::mpsc;

use crate::{instance, model::Model, ui};

/// The one thing that knows where the main window is and whether it was hidden.
struct Desktop {
    model: Entity<Model>,
    window: Option<(AnyWindowHandle, Option<window::Native>)>,
    tray: Option<tray::Tray>,
    /// The tray labels last set, to follow the UI language.
    labels: (&'static str, &'static str),
    /// Closed to the tray, as opposed to minimized or never shown yet.
    hidden: bool,
    _language: Subscription,
}

impl Global for Desktop {}

/// Keeps the model at hand and follows its language, before there is a window.
pub fn install(model: Entity<Model>, cx: &mut App) {
    let language = cx.observe(&model, |model, cx| relabel(&model, cx));
    cx.set_global(Desktop {
        model,
        window: None,
        tray: None,
        labels: ("", ""),
        hidden: false,
        _language: language,
    });
}

/// Adds the tray icon, once the window exists.
pub fn attach(handle: AnyWindowHandle, cx: &mut AsyncApp) {
    let native = handle
        .update(cx, |_, window, _| window::native(window))
        .ok()
        .flatten();
    let (commands, mut chosen) = mpsc::unbounded_channel();
    let model = cx.update(|cx| {
        let desktop = cx.global_mut::<Desktop>();
        desktop.window = Some((handle, native));
        desktop.model.clone()
    });
    let labels = cx.update(|cx| labels(&model, cx));
    // Outside any update: registering with the shell pumps messages.
    let (open, quit) = titled(labels);
    let tray = match tray::Tray::new(&open, &quit, commands) {
        Ok(tray) => Some(tray),
        // Closing then minimizes, so the app never disappears with no way back.
        Err(error) => {
            eprintln!("Could not add the tray icon: {error}");
            None
        }
    };
    cx.update(|cx| {
        let desktop = cx.global_mut::<Desktop>();
        desktop.tray = tray;
        desktop.labels = labels;
    });
    cx.spawn(async move |cx| {
        while let Some(command) = chosen.recv().await {
            cx.update(|cx| match command {
                tray::Command::Open => restore(cx),
                tray::Command::Quit => quit_from_tray(cx),
            });
        }
    })
    .detach();
}

fn labels(model: &Entity<Model>, cx: &App) -> (&'static str, &'static str) {
    let store = &model.read(cx).store;
    (store.tr("native.openVerre"), store.tr("native.quit"))
}

/// "Open" names the copy it opens, so side-by-side ones can be told apart.
fn titled((open, quit): (&'static str, &'static str)) -> (String, String) {
    (instance::title(open), quit.to_owned())
}

fn relabel(model: &Entity<Model>, cx: &mut App) {
    let labels = labels(model, cx);
    let desktop = cx.global_mut::<Desktop>();
    if desktop.labels == labels {
        return;
    }
    if let Some(tray) = &desktop.tray {
        let (open, quit) = titled(labels);
        tray.set_labels(&open, &quit);
        desktop.labels = labels;
    }
}

/// Called as the window is asked to close. With "close to tray" on it is taken off the screen
/// instead, and reported as not visible.
pub fn close_to_tray(model: &Entity<Model>, window: &mut Window, cx: &mut App) -> bool {
    if !model.read(cx).backend.core.home.close_to_tray() {
        return false;
    }
    let desktop = cx.global_mut::<Desktop>();
    let native = desktop
        .window
        .and_then(|(_, native)| native)
        .filter(|_| window::CAN_HIDE && desktop.tray.is_some());
    match native {
        Some(native) => {
            desktop.hidden = true;
            native.hide();
            model.update(cx, |model, cx| {
                model.act(cx, |store| store.set_visible(false))
            });
        }
        // Nothing to come back from, so the window stays within reach.
        None => window.minimize_window(),
    }
    true
}

/// Brings the window back from the tray, the Dock or behind other windows.
pub fn restore(cx: &mut App) {
    if !cx.has_global::<Desktop>() {
        return;
    }
    let desktop = cx.global_mut::<Desktop>();
    let Some((handle, native)) = desktop.window else {
        return;
    };
    let hidden = std::mem::take(&mut desktop.hidden);
    let model = desktop.model.clone();
    cx.spawn(async move |cx| {
        // Activating shows a window that was never shown, but not one that was hidden since.
        if let Some(native) = native.filter(|_| hidden) {
            native.show();
        }
        let _ = handle.update(cx, |_, window, cx| {
            cx.activate(true);
            window.activate_window();
        });
        model.update(cx, |model, cx| {
            model.act(cx, |store| store.set_visible(true))
        });
    })
    .detach();
}

/// Quitting stops the agents, so work in the background is asked about first, in the window.
fn quit_from_tray(cx: &mut App) {
    let desktop = cx.global::<Desktop>();
    let model = desktop.model.clone();
    if !model.read(cx).backend.core.has_active_work() {
        cx.quit();
        return;
    }
    let Some((handle, _)) = desktop.window else {
        return;
    };
    restore(cx);
    let _ = handle.update(cx, |_, window, cx| ui::ask_quit(&model, window, cx));
}

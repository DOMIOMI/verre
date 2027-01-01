//! What ties the app to the desktop: the tray and hiding to it, system notifications, alert
//! sounds and the taskbar badge.

pub mod chime;
pub mod clipboard;
pub mod microphone;
#[cfg(windows)]
mod repaint;
mod taskbar;
mod tray;
pub(crate) mod window;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui_kit::*;
use serde_json::{Value, json};
use tokio::sync::{broadcast::error::RecvError, mpsc, oneshot};
use verre_client::{RequestError, notify::Badge};
use verre_core::Core;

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
    badge: Badge,
    _language: Subscription,
}

impl Global for Desktop {}

/// Whether the window is shown, minimized or not, readable off the UI thread so that an update's
/// restart can bring it back the same way.
static ON_SCREEN: AtomicBool = AtomicBool::new(true);

pub fn on_screen() -> bool {
    ON_SCREEN.load(Ordering::Acquire)
}

pub fn set_on_screen(shown: bool) {
    ON_SCREEN.store(shown, Ordering::Release);
}

/// Sets up what has to exist before the window does: the identity notifications are shown under,
/// their delivery, and the place effects are kept until there is a window.
pub fn install(model: Entity<Model>, core: Arc<Core>, cx: &mut App) {
    let (identity, name) = instance::identity();
    cx.set_app_identity(identity, &name);
    listen_for_popups(core, cx);
    let language = cx.observe(&model, |model, cx| relabel(&model, cx));
    cx.set_global(Desktop {
        model,
        window: None,
        tray: None,
        labels: ("", ""),
        hidden: false,
        badge: Badge::NONE,
        _language: language,
    });
}

/// Adds the tray icon and puts the badge on the window, once both exist.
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
    if let Some(native) = native {
        taskbar::attach(native);
        #[cfg(windows)]
        repaint::attach(native);
    }
    let (open, quit) = titled(labels);
    let tray = match tray::Tray::new(&open, &quit, commands) {
        Ok(tray) => Some(tray),
        // Closing then minimizes, so the app never disappears with no way back.
        Err(error) => {
            eprintln!("Could not add the tray icon: {error}");
            None
        }
    };
    let badge = cx.update(|cx| {
        let desktop = cx.global_mut::<Desktop>();
        desktop.tray = tray;
        desktop.labels = labels;
        desktop.badge
    });
    if let Some(native) = native {
        taskbar::show(native, badge);
    }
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
            set_on_screen(false);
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
    set_on_screen(true);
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

/// Quitting stops the agents, so work in the background is asked about first, in the window. So is
/// a draft that is not on disk.
fn quit_from_tray(cx: &mut App) {
    let desktop = cx.global::<Desktop>();
    let model = desktop.model.clone();
    let model_now = model.read(cx);
    if !model_now.backend.core.has_active_work() && !model_now.store.would_lose_drafts() {
        cx.quit();
        return;
    }
    let Some((handle, _)) = desktop.window else {
        return;
    };
    restore(cx);
    let _ = handle.update(cx, |_, window, cx| ui::ask_quit(&model, window, cx));
}

/// Keeps the taskbar or Dock count in step with the store's.
pub fn set_badge(badge: Badge, cx: &mut App) {
    if !cx.has_global::<Desktop>() {
        return;
    }
    let desktop = cx.global_mut::<Desktop>();
    desktop.badge = badge;
    let Some(native) = desktop.window.and_then(|(_, native)| native) else {
        return;
    };
    // Outside any update: talking to the taskbar pumps messages.
    cx.spawn(async move |_| taskbar::show(native, badge))
        .detach();
}

/// Shows the system notifications the core lets through, and opens the thread of a clicked one.
fn listen_for_popups(core: Arc<Core>, cx: &mut App) {
    let mut notifications = core.notify_subscribe();
    cx.on_system_notification_response(move |response, cx| clicked(&core, &response.tag, cx));
    cx.spawn(async move |cx| {
        loop {
            let params = match notifications.recv().await {
                Ok(params) => params,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            };
            let notification = SystemNotification {
                tag: popup_tag(params.thread_id.as_deref(), params.host_id.as_deref()).into(),
                title: params.title.into(),
                body: params.body.into(),
                actions: Vec::new(),
            };
            cx.update(|cx| cx.show_system_notification(notification));
        }
    })
    .detach();
}

fn clicked(core: &Core, tag: &str, cx: &mut App) {
    restore(cx);
    if let Some((thread, host)) = popup_target(tag) {
        core.emit_navigate(thread, host);
    }
}

/// One notification per thread, so a newer one replaces it, and it says where a click leads.
fn popup_tag(thread: Option<&str>, host: Option<&str>) -> String {
    json!([thread, host]).to_string()
}

fn popup_target(tag: &str) -> Option<(String, Option<String>)> {
    let (thread, host): (Option<String>, Option<String>) = serde_json::from_str(tag).ok()?;
    Some((thread?, host))
}

/// The popup of the Notifications page's Test button. The core drops it unless popups are on.
pub fn test_popup(
    model: &Entity<Model>,
    cx: &mut App,
) -> oneshot::Receiver<Result<Value, RequestError>> {
    model.update(cx, |model, cx| {
        let params = json!({
            "title": model.store.tr("app.name"),
            "body": model.store.tr("settings.notificationsTestBody"),
        });
        model.ask(cx, "app.notify", params)
    })
}

#[cfg(test)]
mod tests {
    // Not a glob: GPUI's own `test` attribute would shadow the standard one.
    use super::{popup_tag, popup_target};

    #[test]
    fn a_popup_tag_says_which_thread_to_open() {
        assert_eq!(
            popup_target(&popup_tag(Some("claude:a|b"), None)),
            Some(("claude:a|b".into(), None))
        );
        assert_eq!(
            popup_target(&popup_tag(Some("t"), Some("h"))),
            Some(("t".into(), Some("h".into())))
        );
        assert_eq!(popup_target(&popup_tag(None, None)), None);
        assert_eq!(popup_target("not a tag"), None);
    }
}

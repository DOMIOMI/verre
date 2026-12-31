//! The store as a GPUI entity: applies frames and actions, then carries out what they ask for.

use std::{collections::HashMap, sync::Arc, time::Duration};

use gpui_kit::{Context, EventEmitter, Task};
use serde::de::DeserializeOwned;
use tokio::sync::oneshot;
use verre_client::{
    RequestError,
    store::{Effect, Init, Route, Store},
    theme::{Mode, edit::CustomTheme},
};

use crate::{
    backend::{ANY_WINDOW, Backend, Incoming},
    desktop,
};

/// Fills a menu opened at a point.
pub type MenuBuilder = std::rc::Rc<
    dyn Fn(
        gpui_kit::component::menu::PopupMenu,
        &mut gpui_kit::Window,
        &mut Context<gpui_kit::component::menu::PopupMenu>,
    ) -> gpui_kit::component::menu::PopupMenu,
>;

pub enum ModelEvent {
    FocusComposer(String),
    /// Show a menu at this window position.
    Menu(gpui_kit::Point<gpui_kit::Pixels>, MenuBuilder),
    /// Put the caret at the end of this thread's side question box.
    FocusSide(String),
    /// Show a picture over the whole window.
    Lightbox(crate::ui::Picture),
    /// The window started over on another host; views built for the last one are stale.
    HostSwitched,
    /// Files dropped on the window.
    Drop(Vec<std::path::PathBuf>),
    /// Preferences that shape the look changed.
    ThemeChanged,
}

pub struct Model {
    pub store: Store,
    pub backend: Arc<Backend>,
    timer: Option<(i64, Task<()>)>,
    theme_key: String,
    pub system_dark: bool,
    /// The window is narrower than the two-column layout needs (under 768 design pixels).
    pub narrow: bool,
    /// How wide the page of a thread is, in design pixels.
    pub page_width: f32,
    /// The drawer lies over the page instead of beside it.
    pub drawer_covers: bool,
    /// The sidebar drawer of a narrow window is open.
    pub sidebar_overlay: bool,
    /// A theme draft being edited, shown on the whole app without being saved.
    pub theme_preview: Option<(Mode, verre_client::theme::Tokens)>,
    /// Theme changes left unsaved, by what the editor was opened from.
    pub theme_drafts: HashMap<String, CustomTheme>,
    /// A switch of host is waiting for preferences to be stored.
    switching: bool,
}

/// How long a switch of host waits for preferences to reach their cores.
const SWITCH_WAIT: Duration = Duration::from_millis(1500);

impl EventEmitter<ModelEvent> for Model {}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

fn system_locales() -> Vec<String> {
    sys_locale::get_locales().collect()
}

impl Model {
    pub fn new(backend: Arc<Backend>, visible: bool, cx: &mut Context<Self>) -> Self {
        let store = Store::new(Init {
            host: None,
            recovery: backend.recovery_snapshot(),
            visible,
            prefs: Default::default(),
            system_locales: system_locales(),
            now: now_ms(),
        });
        if let Some(mut receiver) = backend.take_receiver() {
            cx.spawn(async move |this, cx| {
                while let Some(first) = receiver.recv().await {
                    let mut batch = vec![first];
                    // Streaming sends many small events; apply what is there in one go.
                    while batch.len() < 256 {
                        match receiver.try_recv() {
                            Ok(next) => batch.push(next),
                            Err(_) => break,
                        }
                    }
                    let applied = this.update(cx, |model, cx| {
                        let current = model.backend.generation();
                        model.act(cx, |store| {
                            // What a dropped connection still had belongs to another window state.
                            for (_, incoming) in batch
                                .into_iter()
                                .filter(|(of, _)| [current, ANY_WINDOW].contains(of))
                            {
                                match incoming {
                                    Incoming::Frame(conn, frame) => store.handle(conn, frame),
                                    Incoming::Uploaded(id, result) => store.uploaded(id, result),
                                    Incoming::Attachment(id, result) => {
                                        store.attachment_loaded(id, result)
                                    }
                                    Incoming::Drafts(result) => store.drafts_written(result),
                                }
                            }
                        });
                    });
                    if applied.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        let mut model = Self {
            store,
            backend,
            timer: None,
            theme_key: String::new(),
            system_dark: false,
            narrow: false,
            page_width: 0.,
            drawer_covers: false,
            sidebar_overlay: false,
            theme_preview: None,
            theme_drafts: HashMap::new(),
            switching: false,
        };
        model.pump(cx);
        model
    }

    /// Runs an action on the store and carries out what it asks for.
    pub fn act<T>(&mut self, cx: &mut Context<Self>, action: impl FnOnce(&mut Store) -> T) -> T {
        self.store.set_now(now_ms());
        let before = self.store.revision;
        let out = action(&mut self.store);
        self.pump(cx);
        if self.store.revision != before {
            cx.notify();
        }
        out
    }

    /// Sends a request whose answer the caller handles itself.
    pub fn ask<T: DeserializeOwned + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        method: &'static str,
        params: serde_json::Value,
    ) -> oneshot::Receiver<Result<T, RequestError>> {
        let (sender, receiver) = oneshot::channel();
        self.act(cx, |store| {
            store.call::<T>(method, params, move |_, result| {
                let _ = sender.send(result);
            })
        });
        receiver
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        let (requests, effects) = self.store.take();
        // Effects first: a draft is written before the message it covers is sent.
        for effect in effects {
            match effect {
                Effect::WriteRecovery(value) => self.backend.write_recovery(value),
                Effect::Upload { attachment, source } => self.backend.upload(attachment, source),
                Effect::RemoveAttachment(reference) => self.backend.remove_attachment(&reference),
                Effect::ReadAttachment {
                    attachment,
                    reference,
                } => self.backend.read_attachment(attachment, reference),
                Effect::Copy(text) => {
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text))
                }
                Effect::FocusComposer(key) => cx.emit(ModelEvent::FocusComposer(key)),
                Effect::Chime(kind, sound) => drop(desktop::chime::play(kind, sound)),
                Effect::Badge(badge) => desktop::set_badge(badge, cx),
                Effect::SwitchHost { host, thread } => self.switch_host(host, thread, cx),
                Effect::ConnectHost(host) => self.backend.watch(host),
                Effect::DisconnectHost(host) => self.backend.unwatch(host),
            }
        }
        for request in requests {
            self.backend.send(request);
        }
        let key = format!(
            "{}|{:?}|{}|{}|{}|{}|{:?}|{}",
            self.store.ui.theme_id,
            self.store.ui.theme,
            self.store.ui.font_sans,
            self.store.ui.font_mono,
            self.store.ui.chat_font_size,
            self.store.ui.ui_zoom,
            self.store.ui.font_style,
            self.store.ui.custom_themes.len(),
        );
        if key != self.theme_key {
            self.theme_key = key;
            cx.emit(ModelEvent::ThemeChanged);
        }
        self.arm_timer(cx);
    }

    /// Starts over on `host`, as the web reloads its page, so nothing of one host reaches another.
    fn switch_host(
        &mut self,
        host: Option<String>,
        thread: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if std::mem::replace(&mut self.switching, true) {
            return;
        }
        let deadline = std::time::Instant::now() + SWITCH_WAIT;
        cx.spawn(async move |this, cx| {
            loop {
                let settled = this.read_with(cx, |this, _| this.store.prefs_settled());
                if settled.unwrap_or(true) || std::time::Instant::now() >= deadline {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
            }
            let _ = this.update(cx, |this, cx| this.restart(host, thread, cx));
        })
        .detach();
    }

    fn restart(&mut self, host: Option<String>, thread: Option<String>, cx: &mut Context<Self>) {
        self.switching = false;
        self.backend.restart(host.clone());
        self.store = Store::new(Init {
            host,
            recovery: self.backend.recovery_snapshot(),
            visible: self.store.visible,
            prefs: verre_client::prefs::split(&self.store.prefs).0,
            system_locales: system_locales(),
            now: now_ms(),
        });
        if let Some(thread) = thread {
            self.store.navigate(Route::Thread(thread), false);
        }
        self.timer = None;
        self.sidebar_overlay = false;
        self.theme_preview = None;
        cx.emit(ModelEvent::HostSwitched);
        self.pump(cx);
        cx.notify();
    }

    fn arm_timer(&mut self, cx: &mut Context<Self>) {
        let Some(deadline) = self.store.next_deadline() else {
            return;
        };
        if self
            .timer
            .as_ref()
            .is_some_and(|(armed, _)| *armed <= deadline)
        {
            return;
        }
        let delay = Duration::from_millis((deadline - now_ms()).max(1) as u64);
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |model, cx| {
                model.timer = None;
                model.act(cx, |_| {});
            });
        });
        self.timer = Some((deadline, task));
    }

    pub fn mode(&self) -> Mode {
        use verre_client::prefs::ThemePref;
        match self.store.ui.theme {
            ThemePref::Light => Mode::Light,
            ThemePref::Dark => Mode::Dark,
            ThemePref::System if self.system_dark => Mode::Dark,
            ThemePref::System => Mode::Light,
        }
    }
}

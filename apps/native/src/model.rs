//! The store as a GPUI entity: applies frames and actions, then carries out what they ask for.

use std::{sync::Arc, time::Duration};

use gpui_kit::{Context, EventEmitter, Task};
use serde::de::DeserializeOwned;
use tokio::sync::oneshot;
use verre_client::{
    RequestError,
    store::{Effect, Init, Store},
    theme::Mode,
};

use crate::{
    backend::{Backend, Incoming},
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
    /// The sidebar drawer of a narrow window is open.
    pub sidebar_overlay: bool,
    /// A theme draft being edited, shown on the whole app without being saved.
    pub theme_preview: Option<(Mode, verre_client::theme::Tokens)>,
}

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
        // Drafts and preferences still waiting for their debounce are written before exit.
        cx.on_app_quit(|this, cx| {
            this.act(cx, |store| store.flush());
            async {}
        })
        .detach();
        let store = Store::new(Init {
            host: None,
            recovery: backend.recovery_snapshot(),
            visible,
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
                        model.act(cx, |store| {
                            for incoming in batch {
                                match incoming {
                                    Incoming::Frame(conn, frame) => store.handle(conn, frame),
                                    Incoming::Uploaded(id, result) => store.uploaded(id, result),
                                    Incoming::Attachment(id, result) => {
                                        store.attachment_loaded(id, result)
                                    }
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
            sidebar_overlay: false,
            theme_preview: None,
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
                Effect::FocusComposer(key) => cx.emit(ModelEvent::FocusComposer(key)),
                Effect::Chime(kind, sound) => drop(desktop::chime::play(kind, sound)),
                Effect::Badge(badge) => desktop::set_badge(badge, cx),
                Effect::SwitchHost { .. } => {}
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

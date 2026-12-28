//! The composer's microphone: tap or hold to dictate into the draft, ported from
//! `VoiceButton.tsx`. It lives and dies with its composer, which releases the device.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use base64::Engine as _;
use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    input::TextareaState,
    popover::Popover,
    spinner::Spinner,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Map, Value, json};
use verre_client::{
    keyboard::{self, Command, Press},
    store::{Route, SettingsSection, Store, ToastKind, Undo},
    voice::{
        Act, AudioSegment, Gesture, Phase, Polish, Recording, Session, Source, Span, context_terms,
        insert_transcript, size_label,
    },
};
use verre_proto::rpc::{VoiceCleanupResult, VoiceModelInfo, VoiceStatus, VoiceTranscribeResult};

use super::{widgets, widgets::dp};
use crate::{
    desktop::microphone::{Event, Failure, Microphone},
    model::Model,
    theme,
};

/// Polishing gives up after this long and keeps the words as recognised.
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(18);

/// The draft was typed into; the composer takes it over.
pub struct Typed;

/// The model's name in the interface language, else the server's.
pub fn model_label(store: &Store, model: &VoiceModelInfo) -> String {
    known(&model.id).map_or_else(
        || model.name.clone(),
        |id| store.tr(&format!("voice.model.{id}")).to_owned(),
    )
}

pub fn model_description(store: &Store, model: &VoiceModelInfo) -> String {
    known(&model.id).map_or_else(
        || model.description.clone(),
        |id| store.tr(&format!("voice.model.{id}.desc")).to_owned(),
    )
}

fn known(id: &str) -> Option<&str> {
    ["qwen3-asr-1.7b", "qwen3-asr", "funasr-nano", "sense-voice"]
        .contains(&id)
        .then_some(id)
}

/// Download progress in percent and the message key for its stage.
pub fn progress(store: &Store) -> (u64, &'static str) {
    let progress = store.voice_progress.as_ref();
    let percent = progress
        .filter(|p| p.total_bytes > 0)
        .map_or(0, |p| (p.downloaded_bytes * 100 / p.total_bytes).min(100));
    let stage = match progress.map(|p| p.stage.as_str()) {
        Some("moving") => "voice.moving",
        Some(stage) if stage.starts_with("extracting") => "voice.extracting",
        _ => "voice.downloading",
    };
    (percent, stage)
}

pub fn installing(store: &Store) -> bool {
    store.voice.as_ref().is_some_and(|voice| voice.installing)
        || store.voice_progress.as_ref().is_some_and(|p| !p.done)
}

pub fn progress_track(percent: u64, cx: &App) -> Div {
    div()
        .h(dp(6.))
        .w_full()
        .overflow_hidden()
        .rounded_full()
        .bg(theme::color(cx, "muted"))
        .child(
            div()
                .h_full()
                .w(relative(percent as f32 / 100.))
                .bg(theme::color(cx, "primary")),
        )
}

pub struct VoiceControl {
    model: Entity<Model>,
    input: Entity<TextareaState>,
    cwd: Option<String>,
    agent_name: String,
    draft_key: String,
    phase: Phase,
    gesture: Gesture,
    session: Session,
    microphone: Option<Microphone>,
    events: Option<Task<()>>,
    clock: Option<Task<()>>,
    elapsed: u64,
    level: f32,
    queue: VecDeque<AudioSegment>,
    /// The transcription in flight.
    sending: Option<Task<()>>,
    busy: bool,
    /// The finished recording, until its last segment is typed.
    ended: Option<Recording>,
    /// The recording being polished, with the timeout and the request.
    cleaning: Option<Recording>,
    cleanup: Option<[Task<()>; 2]>,
    setup_open: bool,
    focus: FocusHandle,
    started: Instant,
    _observe: Subscription,
}

impl EventEmitter<Typed> for VoiceControl {}

impl VoiceControl {
    pub fn new(model: Entity<Model>, input: Entity<TextareaState>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&model, |_, _, cx| cx.notify());
        Self {
            model,
            input,
            cwd: None,
            agent_name: String::new(),
            draft_key: String::new(),
            phase: Phase::Idle,
            gesture: Gesture::default(),
            session: Session::default(),
            microphone: None,
            events: None,
            clock: None,
            elapsed: 0,
            level: 0.,
            queue: VecDeque::new(),
            sending: None,
            busy: false,
            ended: None,
            cleaning: None,
            cleanup: None,
            setup_open: false,
            focus: cx.focus_handle(),
            started: Instant::now(),
            _observe: observe,
        }
    }

    /// What the box writes to; another draft drops the dictation.
    pub fn set_target(
        &mut self,
        draft_key: &str,
        cwd: Option<&str>,
        agent_name: &str,
        cx: &mut Context<Self>,
    ) {
        if self.draft_key != draft_key {
            self.cancel(cx);
            self.setup_open = false;
            self.draft_key = draft_key.to_owned();
        }
        self.cwd = cwd.map(str::to_owned);
        self.agent_name = agent_name.to_owned();
    }

    fn now(&self) -> i64 {
        self.started.elapsed().as_millis() as i64
    }

    fn voice<'a>(&self, cx: &'a App) -> Option<&'a VoiceStatus> {
        self.model.read(cx).store.voice.as_ref()
    }

    fn params(&self, mut params: Map<String, Value>) -> Value {
        let terms = context_terms(self.cwd.as_deref(), Some(&self.agent_name));
        if !terms.is_empty() {
            params.insert("contextTerms".into(), json!(terms));
        }
        Value::Object(params)
    }

    fn toast(&self, key: &'static str, cx: &mut Context<Self>) {
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| store.toast_info(store.tr(key).to_owned()))
        });
    }

    fn toast_error(&self, message: String, cx: &mut Context<Self>) {
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| store.toast_error(message))
        });
    }

    // --- the shortcut ----------------------------------------------------------------------

    /// Whether this key press is the hold shortcut, which then never reaches the box.
    pub fn is_shortcut(&self, press: &Press, cx: &App) -> bool {
        let bindings = &self.model.read(cx).store.ui.keybindings;
        press.matches(keyboard::binding(bindings, Command::VoiceHold))
    }

    pub fn shortcut_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.press(Source::Keyboard, window, cx);
    }

    pub fn key_up(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let act = self.gesture.key_up(self.now(), key, self.phase);
        self.apply(act, window, cx);
    }

    pub fn modifiers(&mut self, held: &Press, window: &mut Window, cx: &mut Context<Self>) {
        let act = self.gesture.modifiers(self.now(), held, self.phase);
        self.apply(act, window, cx);
    }

    pub fn blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let act = self.gesture.blur(self.now(), self.phase);
        self.apply(act, window, cx);
    }

    /// Escape cancels recording, or skips polishing; false when there is neither.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if matches!(self.phase, Phase::Starting | Phase::Recording) {
            self.cancel(cx);
        } else if self.cleaning.is_some() {
            self.finish_cleanup(None, window, cx);
        } else {
            return false;
        }
        true
    }

    fn press(&mut self, source: Source, window: &mut Window, cx: &mut Context<Self>) {
        let bindings = &self.model.read(cx).store.ui.keybindings;
        let shortcut = keyboard::binding(bindings, Command::VoiceHold).to_owned();
        let ready = self.voice(cx).is_some_and(|voice| voice.ready);
        let act = self
            .gesture
            .press(self.now(), source, &shortcut, self.phase, ready);
        self.apply(act, window, cx);
    }

    fn pointer_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let act = self.gesture.pointer_up(self.now(), self.phase);
        self.apply(act, window, cx);
    }

    fn apply(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Nothing => {}
            Act::Begin => self.begin(window, cx),
            Act::Stop => self.stop(cx),
            Act::Cancel => self.cancel(cx),
        }
    }

    // --- recording -------------------------------------------------------------------------

    fn begin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.phase != Phase::Idle {
            return;
        }
        self.reset();
        let warm = self.voice(cx).is_some_and(|voice| {
            voice.mode == "local" || (voice.cleanup && voice.cleanup_provider == "local")
        });
        if warm {
            let params = self.params(Map::new());
            self.model.update(cx, |model, cx| {
                drop(model.ask::<Value>(cx, "voice.warmup", params))
            });
        }
        self.phase = Phase::Starting;
        let (microphone, mut events) = Microphone::open();
        self.microphone = Some(microphone);
        self.events = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                let event = events.recv().await;
                let last = !matches!(
                    event,
                    Some(Event::Started | Event::Level(_) | Event::Segment(_))
                );
                let alive = this.update_in(cx, |this, window, cx| this.event(event, window, cx));
                if last || alive.is_err() {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn event(&mut self, event: Option<Event>, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Some(Event::Started) => {
                if self.phase != Phase::Starting {
                    return;
                }
                self.phase = Phase::Recording;
                // The button goes away; the keyboard must not go with it.
                if self.focus.is_focused(window) {
                    self.input.update(cx, |input, cx| input.focus(window, cx));
                }
                let began = Instant::now();
                self.clock = Some(cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(250))
                            .await;
                        let update = this.update(cx, |this, cx| {
                            let elapsed = began.elapsed().as_secs();
                            if elapsed != this.elapsed {
                                this.elapsed = elapsed;
                                cx.notify();
                            }
                        });
                        if update.is_err() {
                            break;
                        }
                    }
                }));
            }
            Some(Event::Level(level)) => {
                if self.phase == Phase::Recording {
                    self.level = level;
                }
            }
            Some(Event::Segment(segment)) => {
                // Segments cut while stopping belong to the end of the recording.
                if self.session.keep_live(segment.duration_ms) {
                    self.queue.push_back(segment);
                    self.pump(window, cx);
                }
            }
            Some(Event::Stopped(mut recording)) => {
                self.microphone = None;
                self.stopped();
                if !recording.complete {
                    self.toast("voice.cutShort", cx);
                }
                if let Some(audio) = recording.audio.take()
                    && self.session.keep_final(audio.duration_ms)
                {
                    self.queue.push_back(audio);
                }
                self.ended = Some(recording);
                self.pump(window, cx);
            }
            Some(Event::Failed(failure)) => {
                let store = &self.model.read(cx).store;
                let message = match failure {
                    Failure::NoDevice => store.tr("native.noMicrophone").to_owned(),
                    Failure::Denied => store.tr("voice.micDenied").to_owned(),
                    Failure::NoAudio => store.tr("voice.noAudio").to_owned(),
                    Failure::Other(message) => message,
                };
                self.cancel(cx);
                self.toast_error(message, cx);
            }
            // The capture thread ended without saying why.
            None => self.cancel(cx),
        }
        cx.notify();
    }

    fn stopped(&mut self) {
        self.phase = Phase::Transcribing;
        self.gesture.clear();
        self.clock = None;
        self.level = 0.;
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(microphone) = &self.microphone else {
            return;
        };
        microphone.stop();
        self.stopped();
        cx.notify();
    }

    fn reset(&mut self) {
        self.session = Session::default();
        self.microphone = None;
        self.events = None;
        self.clock = None;
        self.elapsed = 0;
        self.level = 0.;
        self.queue.clear();
        self.sending = None;
        self.busy = false;
        self.ended = None;
        self.cleaning = None;
        self.cleanup = None;
    }

    /// Releases the microphone and forgets results still on their way.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.reset();
        self.gesture.clear();
        self.phase = Phase::Idle;
        cx.notify();
    }

    // --- transcription ---------------------------------------------------------------------

    /// Puts text in the box at the caret, or over what `previous` still holds.
    fn write(
        input: &Entity<TextareaState>,
        text: &str,
        previous: Option<&Span>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Span> {
        let state = input.read(cx);
        let inserted = insert_transcript(&state.value(), state.selected_range(), text, previous)?;
        input.update(cx, |input, cx| {
            input.set_value(inserted.draft, window, cx);
            input.set_selected_range(inserted.caret..inserted.caret, cx);
        });
        cx.emit(Typed);
        Some(inserted.span)
    }

    /// Sends segments one at a time, so they are typed in order.
    fn pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(segment) = self.queue.pop_front() else {
            if let Some(recording) = self.ended.take() {
                self.finish(recording, window, cx);
            }
            return;
        };
        let audio = base64::engine::general_purpose::STANDARD.encode(&segment.wav);
        let params = self.params(Map::from_iter([("audioBase64".into(), json!(audio))]));
        let answer = self.model.update(cx, |model, cx| {
            model.ask::<VoiceTranscribeResult>(cx, "voice.transcribe", params)
        });
        self.busy = true;
        let overlapped = segment.overlapped;
        self.sending = Some(cx.spawn_in(window, async move |this, cx| {
            let result = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(result)) => {
                        let input = this.input.clone();
                        this.session
                            .add(&result.text, overlapped, |text, previous| {
                                Self::write(&input, text, previous, window, cx)
                            });
                    }
                    Ok(Err(error)) => {
                        this.session.failed = true;
                        this.toast_error(error.message, cx);
                    }
                    Err(_) => this.session.failed = true,
                }
                this.pump(window, cx);
                cx.notify();
            });
        }));
    }

    fn finish(&mut self, recording: Recording, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.session.transcript().to_owned();
        if raw.is_empty() || !self.voice(cx).is_some_and(|voice| voice.cleanup) {
            return self.conclude(&recording, cx);
        }
        let params = self.params(Map::from_iter([("text".into(), json!(raw))]));
        let answer = self.model.update(cx, |model, cx| {
            model.ask::<VoiceCleanupResult>(cx, "voice.cleanup", params)
        });
        self.cleaning = Some(recording);
        let request = cx.spawn_in(window, async move |this, cx| {
            let result = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_cleanup(result.ok().map(|r| r.map_err(|e| e.message)), window, cx)
            });
        });
        let timeout = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(CLEANUP_TIMEOUT).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.toast("voice.cleanupKeptOriginal", cx);
                this.finish_cleanup(None, window, cx)
            });
        });
        self.cleanup = Some([request, timeout]);
        cx.notify();
    }

    /// `None` when polishing was skipped or timed out.
    fn finish_cleanup(
        &mut self,
        result: Option<Result<VoiceCleanupResult, String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(recording) = self.cleaning.take() else {
            return;
        };
        match result {
            Some(Ok(result)) => {
                let raw = self.session.transcript().to_owned();
                let input = self.input.clone();
                let outcome = self.session.polish(
                    &result.text,
                    result.changed,
                    result.fallback_reason.is_some(),
                    |text, previous| Self::write(&input, text, previous, window, cx),
                );
                match outcome {
                    Polish::Nothing => {}
                    Polish::KeptOriginal => self.toast("voice.cleanupKeptOriginal", cx),
                    Polish::Applied(span) => {
                        let undo = Undo::Polish {
                            key: self.draft_key.clone(),
                            span,
                            raw,
                        };
                        self.model.update(cx, |model, cx| {
                            model.act(cx, |store| {
                                let text = store.tr("voice.polished").to_owned();
                                store.toast_action(ToastKind::Info, text, undo)
                            })
                        });
                    }
                }
            }
            Some(Err(message)) => self.toast_error(message, cx),
            None => {}
        }
        self.cleanup = None;
        self.conclude(&recording, cx);
    }

    fn conclude(&mut self, recording: &Recording, cx: &mut Context<Self>) {
        if let Some(key) = self.session.nothing_heard(recording) {
            self.toast(key, cx);
        }
        self.phase = Phase::Idle;
        self.elapsed = 0;
        cx.notify();
    }

    // --- views -----------------------------------------------------------------------------

    fn pill(&self, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let (finish, cancel) = (
            store.tr("voice.finish").to_owned(),
            store.tr("common.cancel").to_owned(),
        );
        let error = theme::color(cx, "error");
        let text = theme::color(cx, "errorForeground");
        let muted = theme::color(cx, "mutedForeground");
        let accent = theme::color(cx, "accent");
        let round = |id: &'static str| {
            div()
                .id(id)
                .size(dp(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        };
        div()
            .h(dp(28.))
            .flex_none()
            .flex()
            .items_center()
            .gap(dp(4.))
            .rounded_full()
            .border_1()
            .border_color(error.opacity(0.35))
            .bg(error.opacity(0.1))
            .pl(dp(8.))
            .pr(dp(4.))
            .text_xs()
            .text_color(text)
            .child(
                div()
                    .size(dp(12.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .size(dp(8. * (0.85 + self.level * 0.55)))
                            .rounded_full()
                            .bg(error),
                    ),
            )
            .child(div().min_w(dp(28.)).text_center().child(format!(
                "{}:{:02}",
                self.elapsed / 60,
                self.elapsed % 60
            )))
            .when(self.busy || !self.queue.is_empty(), |d| {
                d.child(Spinner::new().xsmall().color(text))
            })
            .child(widgets::with_tooltip(
                round("voice-finish")
                    .bg(error)
                    .child(widgets::icon("square", 10., white()))
                    .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
                finish,
            ))
            .child(widgets::with_tooltip(
                round("voice-cancel")
                    .hover(move |style| style.bg(accent))
                    .child(widgets::icon("x", 12., muted))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                cancel,
            ))
            .into_any_element()
    }

    fn transcribing(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let label = store
            .tr(if self.cleaning.is_some() {
                "voice.cleaning"
            } else {
                "voice.transcribing"
            })
            .to_owned();
        let muted = theme::color(cx, "mutedForeground");
        let wide = window.viewport_size().width >= window.rem_size() * (640. / 16.);
        div()
            .h(dp(28.))
            .flex_none()
            .flex()
            .items_center()
            .gap(dp(6.))
            .px(dp(8.))
            .text_xs()
            .text_color(muted)
            .child(Spinner::new().small().color(muted))
            .when(wide, |d| d.child(label))
            .into_any_element()
    }

    fn microphone_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let model = self.model.read(cx);
        let starting = self.phase == Phase::Starting;
        let label = model.store.tr(if starting {
            "common.cancel"
        } else {
            "voice.dictate"
        });
        let label = if starting {
            label.to_owned()
        } else {
            super::keys::hint(model, label, Command::VoiceHold)
        };
        let muted = theme::color(cx, "mutedForeground");
        let accent = theme::color(cx, "accent");
        let ring = theme::color(cx, "ring");
        let button = div()
            .id("voice-mic")
            .track_focus(&self.focus.clone().tab_stop(true))
            .size(dp(28.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(dp(8.))
            .border_1()
            .border_color(transparent_black())
            .focus_visible(move |style| style.border_color(ring))
            .cursor_pointer()
            .hover(move |style| style.bg(accent))
            .child(if starting {
                Spinner::new().small().color(muted).into_any_element()
            } else {
                widgets::icon("mic", 16., muted).into_any_element()
            })
            // The box keeps the focus and its caret.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    this.press(Source::Pointer, window, cx);
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if event.is_held
                    || key.modifiers.modified()
                    || !matches!(key.key.as_str(), "space" | "enter")
                {
                    return;
                }
                cx.stop_propagation();
                match this.phase {
                    Phase::Starting => this.cancel(cx),
                    Phase::Idle => this.begin(window, cx),
                    Phase::Recording => this.stop(cx),
                    Phase::Transcribing => {}
                }
            }));
        widgets::with_tooltip(button, label).into_any_element()
    }

    /// Shown until a model or endpoint can transcribe.
    fn setup(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        let busy = installing(store);
        let (percent, stage) = progress(store);
        let tooltip = if busy {
            format!("{} {percent}%", store.tr("voice.installing"))
        } else {
            store.tr("voice.dictate").to_owned()
        };
        let muted = theme::color(cx, "mutedForeground");
        let weak = cx.weak_entity();
        let model = self.model.clone();
        let trigger = Button::new("voice-setup")
            .ghost()
            .small()
            .compact()
            .tooltip(tooltip)
            .child(if busy {
                Spinner::new().small().color(muted).into_any_element()
            } else {
                widgets::icon("mic", 16., muted).into_any_element()
            });
        Popover::new("voice-setup-popover")
            .anchor(Anchor::BottomRight)
            .p(dp(12.))
            .trigger(trigger)
            .open(self.setup_open)
            .on_open_change(cx.listener(|this, open: &bool, _, cx| {
                this.setup_open = *open;
                if *open {
                    this.model
                        .update(cx, |model, cx| model.act(cx, |store| store.refresh_voice()));
                }
                cx.notify();
            }))
            .content(move |_, _, cx| {
                let store = &model.read(cx).store;
                let voice = store.voice.clone();
                let title = store.tr("voice.title").to_owned();
                let download = store.tr("voice.download").to_owned();
                let settings = store.tr("sidebar.settings").to_owned();
                let stage = store.tr(stage).to_owned();
                let system_keys = if cfg!(target_os = "macos") {
                    "Fn Fn"
                } else {
                    "Win + H"
                };
                let tip = store.trv("voice.osTip", &[("key", system_keys)]);
                let name = voice.as_ref().map_or_else(String::new, |voice| {
                    voice
                        .models
                        .iter()
                        .find(|m| m.id == voice.active_model_id)
                        .map_or_else(|| voice.model_name.clone(), |m| model_label(store, m))
                });
                let remote = store.app.as_ref().is_some_and(|app| app.remote_client);
                let size = voice.as_ref().map_or(0, |v| v.download_bytes);
                let installable = !remote && voice.as_ref().is_none_or(|v| v.supported);
                let active = voice.map(|v| v.active_model_id);
                let (install, navigate) = (model.clone(), model.clone());
                let close = weak.clone();
                let muted = theme::color(cx, "mutedForeground");
                div()
                    .w(dp(264.))
                    .flex()
                    .flex_col()
                    .gap(dp(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(dp(8.))
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                            .when(size > 0, |d| {
                                d.child(div().text_xs().text_color(muted).child(size_label(size)))
                            }),
                    )
                    .child(div().text_xs().text_color(muted).child(name))
                    .child(if busy {
                        div()
                            .flex()
                            .flex_col()
                            .gap(dp(6.))
                            .child(progress_track(percent, cx))
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .text_size(rems(11. / 16.))
                                    .text_color(muted)
                                    .child(stage)
                                    .child(format!("{percent}%")),
                            )
                    } else {
                        div()
                            .flex()
                            .items_center()
                            .gap(dp(8.))
                            .when(installable, |d| {
                                d.child(
                                    Button::new("voice-download")
                                        .primary()
                                        .small()
                                        .flex_1()
                                        .icon(widgets::lucide("download"))
                                        .label(download)
                                        .on_click(move |_, _, cx| {
                                            let active = active.clone();
                                            install.update(cx, |model, cx| {
                                                model.act(cx, |store| store.install_voice(active))
                                            });
                                        }),
                                )
                            })
                            .child(
                                Button::new("voice-settings")
                                    .outline()
                                    .small()
                                    .icon(widgets::lucide("settings"))
                                    .label(settings)
                                    .on_click(move |_, _, cx| {
                                        let _ = close.update(cx, |this, cx| {
                                            this.setup_open = false;
                                            cx.notify();
                                        });
                                        navigate.update(cx, |model, cx| {
                                            model.act(cx, |store| {
                                                store.navigate(
                                                    Route::Settings(SettingsSection::Voice),
                                                    true,
                                                )
                                            })
                                        });
                                    }),
                            )
                    })
                    .child(
                        div()
                            .text_size(rems(11. / 16.))
                            .text_color(muted.opacity(0.8))
                            .child(tip),
                    )
            })
            .into_any_element()
    }
}

impl Render for VoiceControl {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row = div().flex().flex_none().items_center().gap(dp(6.));
        let nothing = || div().hidden();
        match self.phase {
            Phase::Recording => return row.child(self.pill(cx)),
            Phase::Transcribing => return row.child(self.transcribing(window, cx)),
            Phase::Starting => {}
            Phase::Idle => {
                let store = &self.model.read(cx).store;
                let ready = store.voice.as_ref().is_some_and(|voice| voice.ready);
                if ready {
                    self.setup_open = false;
                } else {
                    let remote = store.app.as_ref().is_some_and(|app| app.remote_client);
                    let supported = store.voice.as_ref().is_none_or(|voice| voice.supported);
                    // Voice is set up on the computer running Verre.
                    if !installing(store) && (remote || !supported) {
                        return nothing();
                    }
                    return row.child(self.setup(cx));
                }
            }
        }
        let holding = self.gesture.held_by() == Some(Source::Pointer);
        let weak = cx.weak_entity();
        row.child(self.microphone_button(cx)).when(holding, |row| {
            // The release counts wherever the pointer is by then.
            row.child(release_watch(weak))
        })
    }
}

fn release_watch(view: WeakEntity<VoiceControl>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    let _ = view.update(cx, |this, cx| {
                        this.pointer_up(window, cx);
                        cx.notify();
                    });
                }
            });
        },
    )
    .absolute()
    .size_0()
}

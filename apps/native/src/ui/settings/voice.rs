//! Settings → Voice: the on-device models, recognition, terms, polishing and endpoints.

use std::collections::{HashMap, HashSet};

use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    spinner::Spinner,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Map, Value, json};
use verre_client::{
    checks::{is_endpoint_url, one_sided_term_lines},
    voice::size_label,
};
use verre_proto::rpc::{VoiceSettings, VoiceStatus};

use super::{
    SettingsView,
    parts::{self, Tone},
};
use crate::{
    theme,
    ui::{
        rows,
        voice::{installing, model_description, model_label, progress, progress_track},
        widgets,
        widgets::dp,
    },
};

const CLEANUP_MODEL: &str = "cleanup-qwen3-4b";
const LANGUAGES: [(&str, &str); 5] = [
    ("zh", "中文"),
    ("en", "English"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("yue", "粵語"),
];

#[derive(Default)]
pub struct State {
    /// The model whose download was started here.
    pending: Option<String>,
    areas: HashMap<&'static str, Area>,
    /// Address fields holding text that was not saved.
    rejected: HashSet<&'static str>,
}

struct Area {
    input: Entity<TextareaState>,
    saved: String,
    _subscription: Subscription,
}

/// The saved value behind a text field, as the field shows it.
fn saved_text(voice: Option<&VoiceSettings>, key: &str) -> String {
    let Some(voice) = voice else {
        return String::new();
    };
    match key {
        "voice-terms" => voice.terms.join("\n"),
        "voice-instructions" => voice.cleanup_instructions.clone().unwrap_or_default(),
        "voice-cleanup-url" => voice.cleanup_url.clone().unwrap_or_default(),
        "voice-cleanup-model" => voice.cleanup_model.clone().unwrap_or_default(),
        "voice-endpoint-url" => voice.endpoint_url.clone().unwrap_or_default(),
        _ => voice.endpoint_model.clone().unwrap_or_default(),
    }
}

/// The settings patch for what a text field holds.
fn patch_of(key: &str, text: &str) -> Value {
    let name = match key {
        "voice-terms" => {
            let lines: Vec<&str> = text
                .split('\n')
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect();
            return json!({ "terms": lines });
        }
        "voice-instructions" => "cleanupInstructions",
        "voice-cleanup-url" => "cleanupUrl",
        "voice-cleanup-model" => "cleanupModel",
        "voice-endpoint-url" => "endpointUrl",
        _ => "endpointModel",
    };
    let value = Some(text.trim()).filter(|text| !text.is_empty());
    Value::Object(Map::from_iter([(name.to_owned(), json!(value))]))
}

/// What polishing does, from the status, else the saved settings, else the legacy default.
fn cleanup_choice(
    status: Option<&VoiceStatus>,
    saved: Option<&VoiceSettings>,
) -> (&'static str, &'static str) {
    let url = saved.is_some_and(|s| s.cleanup_url.as_deref().is_some_and(|u| !u.is_empty()));
    let pick = |values: &[&'static str], a: Option<&str>, b: Option<&str>| {
        [a, b]
            .into_iter()
            .flatten()
            .find_map(|found| values.iter().find(|value| **value == found).copied())
    };
    let mode = pick(
        &["off", "clean", "polish"],
        status.map(|s| s.cleanup_mode.as_str()),
        saved.and_then(|s| s.cleanup_mode.as_deref()),
    )
    .unwrap_or(if url { "clean" } else { "off" });
    let provider = pick(
        &["local", "endpoint"],
        status.map(|s| s.cleanup_provider.as_str()),
        saved.and_then(|s| s.cleanup_provider.as_deref()),
    )
    .unwrap_or(if url { "endpoint" } else { "local" });
    (mode, provider)
}

/// A labelled text control with its hint below.
fn entry(label: Option<String>, control: AnyElement, hint: Option<String>, cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(dp(6.))
        .px(dp(16.))
        .py(dp(12.))
        .children(label.map(|label| div().text_sm().font_weight(FontWeight::MEDIUM).child(label)))
        .child(control)
        .children(hint.map(|hint| {
            div()
                .text_xs()
                .text_color(theme::color(cx, "mutedForeground"))
                .child(hint)
        }))
        .into_any_element()
}

/// A field with a line under it on why its text will not do what it looks like.
fn noted(control: AnyElement, note: Option<(String, &'static str)>, cx: &App) -> AnyElement {
    let Some((text, role)) = note else {
        return control;
    };
    div()
        .flex()
        .flex_col()
        .gap(dp(4.))
        .child(control)
        .child(
            div()
                .text_xs()
                .text_color(theme::color(cx, role))
                .child(text),
        )
        .into_any_element()
}

fn badge(tone: Tone, text: String, cx: &App) -> Div {
    parts::badge(tone, cx).child(text)
}

impl SettingsView {
    fn say(&self, key: &str, cx: &App) -> String {
        self.model.read(cx).store.tr(key).to_owned()
    }

    fn saved_voice(&self, cx: &App) -> Option<VoiceSettings> {
        let settings = self.model.read(cx).store.settings.as_ref();
        settings.map(|settings| settings.voice.clone())
    }

    /// Saves voice settings; a refused text field goes back to the saved value.
    fn save_voice(
        &mut self,
        patch: Value,
        refused: Option<(&'static str, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (send, answer) = tokio::sync::oneshot::channel();
        self.act(cx, |store| {
            store.update_settings(json!({ "voice": patch }), move |store, ok| {
                if ok {
                    store.refresh_voice();
                }
                let _ = send.send(ok);
            })
        });
        let Some((key, submitted)) = refused else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(false) {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.revert_voice(key, &submitted, window, cx)
                });
            }
        })
        .detach();
    }

    fn revert_voice(
        &mut self,
        key: &'static str,
        submitted: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = saved_text(self.saved_voice(cx).as_ref(), key);
        if let Some(area) = self.voice.areas.get(key) {
            let input = area.input.clone();
            let state = input.read(cx);
            if state.value() == submitted && !state.focus_handle(cx).is_focused(window) {
                input.update(cx, |input, cx| input.set_value(saved, window, cx));
            }
        } else if let Some(field) = self.fields.get(key) {
            let state = field.input.read(cx);
            if state.value() == submitted && !state.focus_handle(cx).is_focused(window) {
                self.reset_field(key, saved, window, cx);
            }
        }
    }

    pub(super) fn commit_voice(
        &mut self,
        key: &str,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        const KEYS: [&str; 6] = [
            "voice-terms",
            "voice-instructions",
            "voice-cleanup-url",
            "voice-cleanup-model",
            "voice-endpoint-url",
            "voice-endpoint-model",
        ];
        let Some(key) = KEYS.into_iter().find(|known| *known == key) else {
            return;
        };
        let saved = self.saved_voice(cx);
        // An address the core would refuse stays in its field until fixed.
        if key.ends_with("-url") && !is_endpoint_url(&text) {
            self.voice.rejected.insert(key);
            cx.notify();
            return;
        }
        self.voice.rejected.remove(key);
        if saved.is_none() || text == saved_text(saved.as_ref(), key) {
            return;
        }
        self.save_voice(patch_of(key, &text), Some((key, text)), window, cx);
    }

    /// A single-line voice field.
    fn line(
        &mut self,
        key: &'static str,
        placeholder: &'static str,
        disabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let saved = saved_text(self.saved_voice(cx).as_ref(), key);
        let input: Entity<InputState> = self.field(key, saved, window, cx);
        input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
        let control = div()
            .font_family(rows::mono(cx))
            .text_xs()
            .child(Input::new(&input).small().disabled(disabled))
            .into_any_element();
        let problem = self
            .voice
            .rejected
            .contains(key)
            .then(|| self.say("voice.urlInvalid", cx));
        noted(control, problem.map(|text| (text, "errorForeground")), cx)
    }

    /// A multiline voice field, saved when the focus leaves.
    #[allow(clippy::too_many_arguments)]
    fn area(
        &mut self,
        key: &'static str,
        rows: usize,
        placeholder: String,
        mono: bool,
        disabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let saved = saved_text(self.saved_voice(cx).as_ref(), key);
        let input = if let Some(area) = self.voice.areas.get_mut(key) {
            let focused = area.input.read(cx).focus_handle(cx).is_focused(window);
            let input = area.input.clone();
            if area.saved != saved && !focused {
                area.saved = saved.clone();
                input.update(cx, |input, cx| input.set_value(saved, window, cx));
            }
            input
        } else {
            let value = saved.clone();
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(rows)
                    .default_value(value)
                    .placeholder(placeholder)
            });
            let subscription =
                cx.subscribe_in(&input, window, move |this, input, event, window, cx| {
                    if matches!(event, InputEvent::Blur) {
                        let text = input.read(cx).value().to_string();
                        this.commit_voice(key, text, window, cx);
                    } else if matches!(event, InputEvent::Change) {
                        // Warnings under the field follow what is typed.
                        cx.notify();
                    }
                });
            self.voice.areas.insert(
                key,
                Area {
                    input: input.clone(),
                    saved,
                    _subscription: subscription,
                },
            );
            input
        };
        div()
            .when(mono, |d| d.font_family(rows::mono(cx)).text_xs())
            .child(Textarea::new(&input).disabled(disabled))
            .into_any_element()
    }

    fn install(&mut self, model: String, cx: &mut Context<Self>) {
        self.voice.pending = Some(model.clone());
        self.act(cx, |store| store.install_voice(Some(model)));
    }

    /// Download, and Remove for what was left of one.
    #[allow(clippy::too_many_arguments)]
    fn download_buttons(
        &self,
        model: &str,
        primary: bool,
        disabled: bool,
        partial: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = model.to_owned();
        let download = Button::new(SharedString::from(format!("voice-get:{model}")))
            .small()
            .map(|b| if primary { b.primary() } else { b.outline() })
            .icon(widgets::lucide("download"))
            .label(self.say("voice.download", cx))
            .disabled(disabled)
            .on_click(cx.listener(move |this, _, _, cx| this.install(id.clone(), cx)));
        div()
            .flex()
            .items_center()
            .gap(dp(8.))
            .child(download)
            .when(partial, |d| d.child(self.remove_button(model, busy, cx)))
    }

    fn remove_button(&self, model: &str, disabled: bool, cx: &mut Context<Self>) -> Button {
        let id = model.to_owned();
        Button::new(SharedString::from(format!("voice-remove:{model}")))
            .small()
            .outline()
            .danger()
            .icon(widgets::lucide("trash-2"))
            .label(self.say("voice.uninstall", cx))
            .disabled(disabled)
            .on_click(cx.listener(move |this, _, _, cx| {
                let id = id.clone();
                this.act(cx, |store| store.uninstall_voice(Some(id)))
            }))
    }

    fn percent_button(&self, percent: u64, cx: &App) -> AnyElement {
        Button::new("voice-percent")
            .small()
            .disabled(true)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(6.))
                    .child(
                        Spinner::new()
                            .xsmall()
                            .color(theme::color(cx, "mutedForeground")),
                    )
                    .child(format!("{percent}%")),
            )
            .into_any_element()
    }

    fn progress_row(&self, cx: &App) -> AnyElement {
        let store = &self.model.read(cx).store;
        let (percent, stage) = progress(store);
        let amount = store
            .voice_progress
            .as_ref()
            .filter(|p| p.total_bytes > 0)
            .map_or_else(
                || format!("{percent}%"),
                |p| {
                    format!(
                        "{} / {}",
                        size_label(p.downloaded_bytes),
                        size_label(p.total_bytes)
                    )
                },
            );
        div()
            .flex()
            .flex_col()
            .gap(dp(6.))
            .px(dp(16.))
            .py(dp(12.))
            .child(progress_track(percent, cx))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .text_color(theme::color(cx, "mutedForeground"))
                    .child(store.tr(stage).to_owned())
                    .child(amount),
            )
            .into_any_element()
    }

    fn model_rows(
        &mut self,
        status: Option<&VoiceStatus>,
        remote: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let store = &self.model.read(cx).store;
        let working = installing(store);
        let cleanup = working
            && (self.voice.pending.as_deref() == Some(CLEANUP_MODEL)
                || store
                    .voice_progress
                    .as_ref()
                    .is_some_and(|p| p.stage == "downloading cleanup"));
        let asr = working && !cleanup;
        let busy = remote || working;
        let (percent, _) = progress(store);
        let mut rows = Vec::new();
        let Some(voice) = status else {
            let loading = self.say("common.loading", cx);
            let muted = theme::color(cx, "mutedForeground");
            return vec![parts::row(
                div().text_color(muted).child(loading),
                None,
                None,
                cx,
            )];
        };

        let tone = if voice.accelerator_warning.is_some() {
            Tone::Warning
        } else if voice.accelerator != "cpu" && voice.accelerator_verified {
            Tone::Success
        } else if voice.accelerator != "cpu" {
            Tone::Info
        } else {
            Tone::Secondary
        };
        let detected = store.trv(
            if voice.accelerator_verified {
                "voice.accelerationActive"
            } else {
                "voice.accelerationDetected"
            },
            &[("backend", &voice.accelerator_label)],
        );
        let hint = match &voice.accelerator_warning {
            Some(warning) => div()
                .text_color(theme::color(cx, "warningForeground"))
                .child(warning.clone()),
            None => div().child(self.say("voice.accelerationHint", cx)),
        };
        rows.push(parts::rich_row(
            self.say("voice.acceleration", cx),
            Some(hint.into_any_element()),
            Some(badge(tone, detected, cx).into_any_element()),
            cx,
        ));

        if voice.mode == "local" && voice.installed && !voice.vad_installed {
            let label = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(dp(8.))
                .child(self.say("voice.vadMissing", cx))
                .child(badge(Tone::Warning, self.say("voice.notInstalled", cx), cx));
            let install = if voice.download_bytes > 0 {
                self.model.read(cx).store.trv(
                    "voice.installVad",
                    &[("size", &size_label(voice.download_bytes))],
                )
            } else {
                self.say("voice.download", cx)
            };
            let id = voice.active_model_id.clone();
            let button = Button::new("voice-vad")
                .small()
                .outline()
                .icon(widgets::lucide("download"))
                .label(install)
                .disabled(busy || !voice.supported)
                .on_click(cx.listener(move |this, _, _, cx| this.install(id.clone(), cx)));
            let hint = self.say("voice.vadMissingHint", cx);
            rows.push(parts::row(
                label,
                Some(hint.into()),
                Some(button.into_any_element()),
                cx,
            ));
        }

        if voice.models.is_empty() {
            let name = div()
                .text_color(theme::color(cx, "mutedForeground"))
                .child(voice.model_name.clone());
            let hint = div()
                .text_color(theme::color(cx, "warningForeground"))
                .child(self.say("voice.noLocalModel", cx))
                .into_any_element();
            rows.push(parts::rich_row(name, Some(hint), None, cx));
        }
        for model in &voice.models {
            let store = &self.model.read(cx).store;
            let pending = asr
                && self
                    .voice
                    .pending
                    .as_deref()
                    .unwrap_or(&voice.active_model_id)
                    == model.id;
            let partial = !model.installed && model.installed_bytes > 0;
            let installed_size = size_label(model.installed_bytes);
            let download_size =
                (model.download_bytes > 0).then(|| size_label(model.download_bytes));
            let mut hint = vec![model_description(store, model)];
            if model.installed {
                hint.push(store.trv("voice.diskUsage", &[("size", &installed_size)]));
            } else {
                if partial {
                    hint.push(store.trv("voice.incompleteHint", &[("size", &installed_size)]));
                }
                hint.extend(download_size);
            }
            let (tone, state) = if model.installed && model.active {
                (Tone::Success, "voice.active")
            } else if model.installed {
                (Tone::Secondary, "voice.installed")
            } else if partial {
                (Tone::Warning, "voice.incomplete")
            } else {
                (Tone::Outline, "voice.notInstalled")
            };
            let label = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(dp(8.))
                .child(model_label(store, model))
                .child(badge(tone, store.tr(state).to_owned(), cx));
            let use_label = store.tr("voice.use").to_owned();
            let control = if pending {
                self.percent_button(percent, cx)
            } else if model.installed {
                let id = model.id.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(dp(8.))
                    .when(!model.active, |d| {
                        d.child(
                            Button::new(SharedString::from(format!("voice-use:{}", model.id)))
                                .small()
                                .outline()
                                .label(use_label)
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.act(cx, |store| store.use_voice_model(&id))
                                })),
                        )
                    })
                    .child(self.remove_button(&model.id, busy, cx))
                    .into_any_element()
            } else {
                self.download_buttons(
                    &model.id,
                    model.active,
                    busy || !voice.supported,
                    partial,
                    busy,
                    cx,
                )
                .into_any_element()
            };
            rows.push(parts::row(
                label,
                Some(hint.join(" · ").into()),
                Some(control),
                cx,
            ));
        }
        if asr {
            rows.push(self.progress_row(cx));
        }
        if let Some(error) = &voice.error {
            rows.push(
                div()
                    .px(dp(16.))
                    .py(dp(10.))
                    .text_xs()
                    .text_color(theme::color(cx, "errorForeground"))
                    .child(error.clone())
                    .into_any_element(),
            );
        }
        rows
    }

    /// The built-in polishing model, with its download.
    fn cleanup_model_rows(
        &mut self,
        status: Option<&VoiceStatus>,
        remote: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let store = &self.model.read(cx).store;
        let working = installing(store);
        let downloading = working
            && (self.voice.pending.as_deref() == Some(CLEANUP_MODEL)
                || store
                    .voice_progress
                    .as_ref()
                    .is_some_and(|p| p.stage == "downloading cleanup"));
        let busy = remote || working;
        let (percent, _) = progress(store);
        let installed = status.is_some_and(|v| v.cleanup_installed);
        let bytes = status.map_or(0, |v| v.cleanup_installed_bytes);
        let download = status.map_or(0, |v| v.cleanup_download_bytes);
        let supported = status.is_none_or(|v| v.cleanup_supported);
        let partial = !installed && bytes > 0;
        let name = status
            .map(|v| v.cleanup_model_name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Qwen3-4B Instruct (Q4_K_M)".into());
        let (tone, state) = if installed {
            (Tone::Success, "voice.installed")
        } else if partial {
            (Tone::Warning, "voice.incomplete")
        } else {
            (Tone::Outline, "voice.notInstalled")
        };
        let label = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(dp(8.))
            .child(name)
            .child(badge(tone, store.tr(state).to_owned(), cx));
        let mut hint = vec![store.tr("voice.cleanupLocalDesc").to_owned()];
        if installed {
            hint.push(store.trv("voice.diskUsage", &[("size", &size_label(bytes))]));
        } else {
            if partial {
                hint.push(store.trv("voice.incompleteHint", &[("size", &size_label(bytes))]));
            }
            if download > 0 {
                hint.push(size_label(download));
            }
        }
        let hint = if supported {
            div().child(hint.join(" · "))
        } else {
            div()
                .text_color(theme::color(cx, "warningForeground"))
                .child(self.say("voice.cleanupLocalUnsupported", cx))
        };
        let control = if downloading {
            self.percent_button(percent, cx)
        } else if installed {
            self.remove_button(CLEANUP_MODEL, busy, cx)
                .into_any_element()
        } else {
            self.download_buttons(CLEANUP_MODEL, true, busy || !supported, partial, busy, cx)
                .into_any_element()
        };
        let mut rows = vec![parts::rich_row(
            label,
            Some(hint.into_any_element()),
            Some(control),
            cx,
        )];
        if downloading {
            rows.push(self.progress_row(cx));
        }
        rows
    }

    pub(super) fn voice_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let store = &self.model.read(cx).store;
        if !installing(store) {
            self.voice.pending = None;
        }
        let status = store.voice.clone();
        let remote = store.remote_device();
        let saved = self.saved_voice(cx);
        let editable = !remote && saved.is_some();
        let (mode, provider) = cleanup_choice(status.as_ref(), saved.as_ref());

        let title = self.say("settings.voice", cx);
        let endpoint = status
            .as_ref()
            .is_some_and(|v| v.mode == "endpoint")
            .then(|| {
                badge(Tone::Info, self.say("voice.endpointActive", cx), cx).into_any_element()
            });
        let mut page = div()
            .flex()
            .flex_col()
            .child(parts::section_title(title, endpoint));
        if remote {
            page = page.child(
                div()
                    .mb(dp(12.))
                    .text_xs()
                    .text_color(theme::color(cx, "mutedForeground"))
                    .child(self.say("settings.hostOnly", cx)),
            );
        }
        let heading = self.say("voice.models", cx);
        let rows = self.model_rows(status.as_ref(), remote, cx);
        page = page
            .child(parts::subtitle(heading, true, cx))
            .child(parts::group(rows, cx));

        let mut rows = Vec::new();
        if status.as_ref().is_some_and(|v| v.language_hint) {
            let current = saved.as_ref().and_then(|v| v.language.clone());
            let found = LANGUAGES
                .iter()
                .find(|(id, _)| Some(*id) == current.as_deref());
            let auto = self.say("voice.languageAuto", cx);
            let mut options = vec![("auto".to_owned(), SharedString::from(auto.clone()))];
            options.extend(
                LANGUAGES
                    .iter()
                    .map(|(id, name)| ((*id).to_owned(), SharedString::from(*name))),
            );
            let select = parts::select(
                "voice-language",
                found.map_or(auto, |(_, name)| (*name).to_owned()),
                options,
                found.map_or("auto", |(id, _)| id).to_owned(),
                !editable,
                |this, value, window, cx| {
                    let language = (value != "auto").then_some(value);
                    this.save_voice(json!({ "language": language }), None, window, cx)
                },
                cx,
            );
            rows.push(parts::row(
                self.say("voice.language", cx),
                None,
                Some(select),
                cx,
            ));
        }
        let developer = saved.as_ref().is_none_or(|v| v.developer_terms);
        let fillers = saved.as_ref().is_some_and(|v| v.remove_fillers);
        for (id, key, label, hint, checked) in [
            (
                "voice-developer",
                "developerTerms",
                "voice.developerTerms",
                "voice.developerTermsHint",
                developer,
            ),
            (
                "voice-fillers",
                "removeFillers",
                "voice.removeFillers",
                "voice.removeFillersHint",
                fillers,
            ),
        ] {
            let label = self.say(label, cx);
            let view = cx.weak_entity();
            let switch = gpui_kit::component::switch::Switch::new(id)
                .checked(checked)
                .accessibility_label(label.clone())
                .disabled(!editable)
                .on_click(move |checked: &bool, window, cx| {
                    let checked = *checked;
                    let _ = view.update(cx, |this, cx| {
                        let patch = Map::from_iter([(key.to_owned(), json!(checked))]);
                        this.save_voice(Value::Object(patch), None, window, cx)
                    });
                });
            let hint = self.say(hint, cx);
            rows.push(parts::row(
                label,
                Some(hint.into()),
                Some(switch.into_any_element()),
                cx,
            ));
        }
        let heading = self.say("voice.recognition", cx);
        page = page
            .child(parts::subtitle(heading, false, cx))
            .child(parts::group(rows, cx));

        let terms = self.area(
            "voice-terms",
            5,
            "Tailscale\n克劳德 = Claude".into(),
            true,
            !editable,
            window,
            cx,
        );
        let typed = self.voice.areas.get("voice-terms");
        let one_sided = typed
            .map(|area| one_sided_term_lines(&area.input.read(cx).value()))
            .filter(|lines| !lines.is_empty())
            .map(|lines| {
                let lines: Vec<String> = lines.iter().map(usize::to_string).collect();
                self.model
                    .read(cx)
                    .store
                    .trv("voice.termsOneSided", &[("lines", &lines.join(", "))])
            });
        let terms = noted(terms, one_sided.map(|text| (text, "warningForeground")), cx);
        let heading = self.say("voice.terms", cx);
        let hint = self.say("voice.termsHint", cx);
        page = page
            .child(parts::subtitle(heading, false, cx))
            .child(parts::group(vec![entry(None, terms, Some(hint), cx)], cx));

        let options = |keys: &[(&'static str, &'static str)], this: &Self, cx: &App| {
            keys.iter()
                .map(|(value, key)| (*value, SharedString::from(this.say(key, cx))))
                .collect::<Vec<_>>()
        };
        let modes = options(
            &[
                ("off", "voice.cleanupMode.off"),
                ("clean", "voice.cleanupMode.clean"),
                ("polish", "voice.cleanupMode.polish"),
            ],
            self,
            cx,
        );
        let modes = parts::segmented_disabled(
            "voice-mode",
            modes,
            mode,
            !editable,
            move |this, next, window, cx| {
                let patch = if next == "off" {
                    json!({ "cleanupMode": "off" })
                } else {
                    json!({ "cleanupMode": next, "cleanupProvider": provider })
                };
                this.save_voice(patch, None, window, cx)
            },
            cx,
        );
        let hint = self.say(&format!("voice.cleanupMode.{mode}.hint"), cx);
        let mut rows = vec![parts::row(
            self.say("voice.cleanupMode", cx),
            Some(hint.into()),
            Some(modes),
            cx,
        )];
        if mode != "off" {
            let providers = options(
                &[
                    ("local", "voice.cleanupProvider.local"),
                    ("endpoint", "voice.cleanupProvider.endpoint"),
                ],
                self,
                cx,
            );
            let providers = parts::segmented_disabled(
                "voice-provider",
                providers,
                provider,
                !editable,
                |this, next, window, cx| {
                    this.save_voice(json!({ "cleanupProvider": next }), None, window, cx)
                },
                cx,
            );
            rows.push(parts::row(
                self.say("voice.cleanupProvider", cx),
                None,
                Some(providers),
                cx,
            ));
            if provider == "local" {
                rows.extend(self.cleanup_model_rows(status.as_ref(), remote, cx));
            } else {
                let url = self.line(
                    "voice-cleanup-url",
                    "http://127.0.0.1:11434/v1/chat/completions",
                    !editable,
                    window,
                    cx,
                );
                let label = self.say("voice.cleanupUrl", cx);
                let hint = self.say("voice.cleanupUrlHint", cx);
                rows.push(entry(Some(label), url, Some(hint), cx));
                let model = self.line("voice-cleanup-model", "qwen3:4b", !editable, window, cx);
                let label = self.say("voice.modelName", cx);
                rows.push(entry(Some(label), model, None, cx));
            }
            let placeholder = self.say("voice.cleanupInstructionsPlaceholder", cx);
            let instructions = self.area(
                "voice-instructions",
                2,
                placeholder,
                false,
                !editable,
                window,
                cx,
            );
            let label = self.say("voice.cleanupInstructions", cx);
            rows.push(entry(Some(label), instructions, None, cx));
        }
        let heading = self.say("voice.cleanup", cx);
        page = page
            .child(parts::subtitle(heading, false, cx))
            .child(parts::group(rows, cx));

        let url = self.line(
            "voice-endpoint-url",
            "http://127.0.0.1:8080/v1/audio/transcriptions",
            !editable,
            window,
            cx,
        );
        let model = self.line("voice-endpoint-model", "whisper-1", !editable, window, cx);
        let url_label = self.say("voice.endpointUrl", cx);
        let url_hint = self.say("voice.endpointUrlHint", cx);
        let model_label = self.say("voice.modelName", cx);
        let rows = vec![
            entry(Some(url_label), url, Some(url_hint), cx),
            entry(Some(model_label), model, None, cx),
        ];
        let heading = self.say("voice.endpointSection", cx);
        page.child(parts::subtitle(heading, false, cx))
            .child(parts::group(rows, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use verre_proto::rpc::VoiceSettings;

    use super::{cleanup_choice, patch_of};

    #[test]
    fn patches_text_fields_as_the_web_does() {
        assert_eq!(
            patch_of("voice-terms", " a \n\nb = c\n"),
            json!({ "terms": ["a", "b = c"] })
        );
        assert_eq!(
            patch_of("voice-cleanup-url", "  "),
            json!({ "cleanupUrl": null })
        );
        assert_eq!(
            patch_of("voice-endpoint-model", " whisper-1 "),
            json!({ "endpointModel": "whisper-1" })
        );
    }

    #[test]
    fn a_legacy_cleanup_url_means_clean_through_the_endpoint() {
        let mut saved = VoiceSettings::default();
        assert_eq!(cleanup_choice(None, Some(&saved)), ("off", "local"));
        saved.cleanup_url = Some("http://127.0.0.1:1/v1".into());
        assert_eq!(cleanup_choice(None, Some(&saved)), ("clean", "endpoint"));
        saved.cleanup_mode = Some("polish".into());
        assert_eq!(cleanup_choice(None, Some(&saved)), ("polish", "endpoint"));
    }
}

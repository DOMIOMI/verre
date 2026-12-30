//! Appearance: mode, the theme gallery and editor, reading layout and fonts.

use std::rc::Rc;

use gpui_kit::component::{
    Disableable as _, IndexPath, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
    input::{Input, InputEvent, InputState, MoveDown, MoveUp, Textarea, TextareaState},
    searchable_list::{SearchableListItem, SearchableVec},
    select::{Select, SelectEvent, SelectState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};
use verre_client::{
    prefs::{ChatWidth, FontStyle, ThemePref, clamp_chat_font_size, font_scale_for_size},
    store::Store,
    theme::{
        self as palettes, Mode, Palette, Tokens,
        edit::{self, Appearance, CustomTheme, ImportError, SEED_ROLES},
    },
};

use super::super::dialogs;
use super::{
    SettingsView,
    parts::{card_surface, group, row, section_title, segmented, segmented_wide, subtitle, switch},
};
use crate::{
    model::now_ms,
    theme,
    ui::{widgets, widgets::dp},
};

const ACCENTS: [(&str, &str); 8] = [
    ("cobalt", "#2563eb"),
    ("terracotta", "#c96442"),
    ("amber", "#b46a1f"),
    ("sage", "#2f855a"),
    ("teal", "#0d9488"),
    ("rose", "#be4b6b"),
    ("violet", "#7c3aed"),
    ("slate", "#475569"),
];

#[derive(Default)]
pub(super) struct State {
    editor: Option<Editor>,
    confirm_delete: Option<String>,
    fonts: Option<Fonts>,
}

struct Fonts {
    interface: Entity<SelectState<SearchableVec<Family>>>,
    mono: Entity<SelectState<SearchableVec<Family>>>,
    _subscriptions: [Subscription; 2],
}

/// Whether a font holds the Latin letters. Some symbol fonts draw pictures in their place, which
/// a full stop as large as a letter gives away.
fn readable(text: &TextSystem, id: FontId) -> bool {
    let width = |ch| text.advance(id, px(16.), ch).map(|size| size.width).ok();
    let Some(letters) = "AZaz09".chars().map(width).collect::<Option<Vec<_>>>() else {
        return false;
    };
    let (Some(stop), Some(letter)) = (width('.'), width('M')) else {
        return false;
    };
    if stop * 10. < letter * 7. {
        return true;
    }
    // One width for all is a code font, unless its full stop is as tall as a letter. Linux gives
    // every glyph the height of the line, which tells nothing.
    let height = |ch| {
        text.typographic_bounds(id, px(16.), ch)
            .map(|bounds| bounds.size.height)
            .ok()
    };
    let (stop, letter) = (height('.'), height('M'));
    letters.iter().all(|width| *width == letters[0])
        && (stop == letter || stop.zip(letter).is_some_and(|(a, b)| a * 2. < b))
}

/// An installed family: its name in the interface's font, so that it can be read, and a sample of
/// its own. An empty value is the default.
#[derive(Clone)]
struct Family {
    value: SharedString,
    label: SharedString,
}

impl SearchableListItem for Family {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(dp(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.label.clone()),
            )
            .when(!self.value.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .font_family(self.value.clone())
                        .child("Aa"),
                )
            })
    }

    fn value(&self) -> &SharedString {
        &self.value
    }
}

struct Editor {
    /// What it was opened from, which its unsaved changes are kept under.
    from: String,
    original: CustomTheme,
    draft: CustomTheme,
    variant: Mode,
    name: Entity<InputState>,
    colors: Vec<ColorRow>,
    _subscriptions: Vec<Subscription>,
}

impl Editor {
    fn mode(&self) -> Mode {
        match self.draft.appearance {
            Appearance::Light => Mode::Light,
            Appearance::Dark => Mode::Dark,
            Appearance::Both => self.variant,
        }
    }
}

struct ColorRow {
    role: &'static str,
    text: Entity<InputState>,
    picker: Entity<ColorPickerState>,
}

fn hsla(value: &str) -> Hsla {
    palettes::parse_color(value)
        .map(|c| {
            Hsla::from(Rgba {
                r: c.r,
                g: c.g,
                b: c.b,
                a: c.a,
            })
        })
        .unwrap_or_else(transparent_black)
}

fn hex_of(color: Hsla) -> String {
    let c = Rgba::from(color);
    palettes::Rgba::opaque(c.r, c.g, c.b).to_hex()
}

/// Accents tuned for light canvases are lifted a little on dark ones to keep their contrast.
fn accent_for(hex: &str, mode: Mode) -> String {
    if mode == Mode::Light {
        return hex.to_owned();
    }
    let (Some(color), Some(white)) = (palettes::parse_color(hex), palettes::parse_color("#ffffff"))
    else {
        return hex.to_owned();
    };
    white.mix(0.22, color).to_hex()
}

fn custom_themes(store: &Store) -> Vec<CustomTheme> {
    store
        .ui
        .custom_themes
        .iter()
        .filter_map(edit::sanitize)
        .collect()
}

/// The id of the theme in effect; an unknown one is the default.
fn active_id(store: &Store) -> String {
    let id = &store.ui.theme_id;
    if palettes::find_built_in(id).is_some() || custom_themes(store).iter().any(|t| &t.id == id) {
        id.clone()
    } else {
        palettes::default_id().to_owned()
    }
}

/// A tiny picture of the app drawn from a palette.
fn miniature(palette: &Palette) -> Div {
    let color = |role: &str| {
        let c = palette.get(role);
        Hsla::from(Rgba {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        })
    };
    let bar = |role: &str, width: f32, opacity: f32| {
        div()
            .h(dp(4.))
            .w(relative(width))
            .rounded_full()
            .bg(color(role).opacity(opacity))
    };
    div()
        .flex()
        .h(dp(72.))
        .w_full()
        .overflow_hidden()
        .bg(color("background"))
        .child(
            div()
                .w(relative(0.28))
                .flex_none()
                .flex()
                .flex_col()
                .gap(dp(6.))
                .px(dp(6.))
                .pt(dp(8.))
                .border_r_1()
                .border_color(color("sidebarBorder"))
                .bg(color("sidebar"))
                .child(bar("sidebarForeground", 0.7, 0.75))
                .child(
                    div()
                        .h(dp(8.))
                        .rounded(dp(2.))
                        .bg(color("sidebarRowActive")),
                )
                .child(bar("sidebarMutedForeground", 0.55, 0.6))
                .child(bar("sidebarMutedForeground", 0.62, 0.6)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(dp(6.))
                .px(dp(8.))
                .pt(dp(8.))
                .child(
                    div()
                        .ml_auto()
                        .h(dp(10.))
                        .w(relative(0.5))
                        .rounded_full()
                        .bg(color("messageSurface")),
                )
                .child(bar("foreground", 0.78, 0.85))
                .child(bar("mutedForeground", 0.56, 0.7))
                .child(
                    div()
                        .mt_auto()
                        .mb(dp(6.))
                        .h(dp(12.))
                        .px(dp(2.))
                        .flex()
                        .items_center()
                        .justify_end()
                        .rounded(dp(4.))
                        .border_1()
                        .border_color(color("border"))
                        .bg(color("card"))
                        .child(div().size(dp(8.)).rounded_full().bg(color("primary"))),
                ),
        )
}

fn low_contrast(store: &Store, ratio: f32) -> String {
    let ratio = format!("{ratio:.1}");
    store.trv("theme.editor.lowContrast", &[("ratio", &ratio)])
}

/// The first of the theme's own appearances whose text is hard to read.
fn hard_to_read(theme: &CustomTheme) -> Option<f32> {
    let modes: &[Mode] = match theme.appearance {
        Appearance::Both => &[Mode::Light, Mode::Dark],
        Appearance::Light => &[Mode::Light],
        Appearance::Dark => &[Mode::Dark],
    };
    modes
        .iter()
        .find_map(|&mode| edit::low_contrast_ratio(&theme.tokens(mode)))
}

fn import_message(store: &Store, error: &ImportError) -> String {
    match error {
        ImportError::Json => store.tr("theme.error.json").into(),
        ImportError::Shape => store.tr("theme.error.shape").into(),
        ImportError::Version => store.tr("theme.error.version").into(),
        ImportError::Missing => store.tr("theme.error.missing").into(),
        ImportError::Invalid(keys) => {
            store.trv("theme.error.invalid", &[("keys", &keys.join(", "))])
        }
    }
}

/// Adds or replaces a theme and selects it.
fn save_theme(store: &mut Store, theme: &CustomTheme) {
    let value = theme.to_value();
    let mut themes = store.ui.custom_themes.clone();
    match themes
        .iter_mut()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(&theme.id))
    {
        Some(entry) => *entry = value,
        None => themes.push(value),
    }
    store.save_pref("customThemes", Value::Array(themes), false);
    store.save_pref("themeId", theme.id.clone().into(), false);
}

impl SettingsView {
    pub(super) fn appearance_editing(&self) -> bool {
        self.appearance.editor.is_some()
    }

    /// Drops a draft being edited and the preview it put on the app.
    /// Unsaved changes wait for the next visit to the same theme.
    pub(super) fn keep_draft(&mut self, cx: &mut App) {
        let Some(draft) = self.finished_draft(cx) else {
            return;
        };
        let Some(Editor { from, original, .. }) = &self.appearance.editor else {
            return;
        };
        let (from, changed) = (from.clone(), draft != *original);
        self.model.update(cx, |model, _| {
            if changed {
                model.theme_drafts.insert(from, draft);
            } else {
                model.theme_drafts.remove(&from);
            }
        });
    }

    pub(super) fn close_editor(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.keep_draft(cx);
        self.drop_editor(window, cx);
    }

    fn cancel_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &self.appearance.editor {
            let from = editor.from.clone();
            self.model
                .update(cx, |model, _| model.theme_drafts.remove(&from));
        }
        self.drop_editor(Some(window), cx);
    }

    fn drop_editor(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if self.appearance.editor.take().is_some() {
            self.model.update(cx, |model, _| model.theme_preview = None);
            theme::apply(&self.model, window, cx);
            cx.notify();
        }
    }

    fn preview_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.appearance.editor else {
            return;
        };
        let preview = (editor.mode(), editor.draft.tokens(editor.mode()));
        self.model
            .update(cx, |model, _| model.theme_preview = Some(preview));
        theme::apply(&self.model, Some(window), cx);
        cx.notify();
    }

    fn open_editor(
        &mut self,
        from: &str,
        draft: CustomTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.keep_draft(cx);
        let preferred = self.model.read(cx).mode();
        let mut draft = draft;
        // Both modes get a seed, so switching the appearance keeps what was edited.
        draft.light = Some(draft.seed(Mode::Light));
        draft.dark = Some(draft.seed(Mode::Dark));
        let original = draft;
        let kept = self.model.read(cx).theme_drafts.get(from).cloned();
        let draft = kept.unwrap_or_else(|| original.clone());
        let name = cx.new(|cx| InputState::new(window, cx).default_value(draft.name.clone()));
        name.update(cx, |input, cx| input.focus(window, cx));
        self.appearance.editor = Some(Editor {
            from: from.to_owned(),
            original,
            draft,
            variant: preferred,
            name,
            colors: Vec::new(),
            _subscriptions: Vec::new(),
        });
        self.build_colors(window, cx);
    }

    /// Fresh colour fields for the mode being edited.
    fn build_colors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.appearance.editor else {
            return;
        };
        let seed = editor.draft.seed(editor.mode());
        let mut colors = Vec::new();
        let mut subscriptions = Vec::new();
        for role in SEED_ROLES {
            let value = seed.get(role).cloned().unwrap_or_default();
            let text = cx.new(|cx| InputState::new(window, cx).default_value(value.clone()));
            let picker = cx.new(|cx| ColorPickerState::new(window, cx).default_value(hsla(&value)));
            subscriptions.push(cx.subscribe_in(
                &text,
                window,
                move |this, input, event: &InputEvent, window, cx| {
                    let typed = input.read(cx).value().trim().to_owned();
                    match event {
                        InputEvent::Change if edit::is_safe_color(&typed) => {
                            this.set_color(role, &typed, window, cx)
                        }
                        InputEvent::Blur => this.sync_color(role, window, cx),
                        _ => {}
                    }
                },
            ));
            subscriptions.push(cx.subscribe_in(
                &picker,
                window,
                move |this, _, event: &ColorPickerEvent, window, cx| {
                    let ColorPickerEvent::Change(Some(color)) = event else {
                        return;
                    };
                    this.set_color(role, &hex_of(*color), window, cx);
                    this.sync_color(role, window, cx);
                },
            ));
            colors.push(ColorRow { role, text, picker });
        }
        if let Some(editor) = &mut self.appearance.editor {
            editor.colors = colors;
            editor._subscriptions = subscriptions;
        }
        self.preview_draft(window, cx);
    }

    fn set_color(&mut self, role: &str, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.appearance.editor else {
            return;
        };
        let mode = editor.mode();
        if editor.draft.seed(mode).get(role).map(String::as_str) == Some(value) {
            return;
        }
        editor.draft.set_seed(mode, role, value);
        if let Some(row) = editor.colors.iter().find(|row| row.role == role) {
            let color = hsla(value);
            row.picker
                .update(cx, |picker, cx| picker.set_value(color, window, cx));
        }
        self.preview_draft(window, cx);
    }

    /// Shows the value in effect again, after invalid input or a pick.
    fn sync_color(&mut self, role: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.appearance.editor else {
            return;
        };
        let value = editor
            .draft
            .seed(editor.mode())
            .get(role)
            .cloned()
            .unwrap_or_default();
        if let Some(row) = editor.colors.iter().find(|row| row.role == role) {
            row.text
                .update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    /// The draft as it would be saved.
    fn finished_draft(&self, cx: &App) -> Option<CustomTheme> {
        let editor = self.appearance.editor.as_ref()?;
        let mut theme = editor.draft.clone();
        let name = editor.name.read(cx).value().trim().to_owned();
        if !name.is_empty() {
            theme.name = name.chars().take(60).collect();
        }
        Some(theme)
    }

    fn save_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(theme) = self.finished_draft(cx) else {
            return;
        };
        self.cancel_editor(window, cx);
        self.act(cx, |store| {
            save_theme(store, &theme);
            let message = store.trv("theme.saved", &[("name", &theme.name)]);
            store.toast_success(message);
        });
    }

    fn start_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = &self.model.read(cx).store;
        let active = active_id(store);
        let name = store.tr("theme.untitled");
        let id = edit::new_id(now_ms());
        let draft = match palettes::find_built_in(&active) {
            Some(theme) => edit::from_built_in(theme, name, id),
            None => {
                let Some(theme) = custom_themes(store).into_iter().find(|t| t.id == active) else {
                    return;
                };
                CustomTheme {
                    id,
                    name: name.to_owned(),
                    ..theme
                }
            }
        };
        self.open_editor("new", draft, window, cx);
    }

    fn delete_theme(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        if self.appearance.confirm_delete.as_deref() != Some(id) {
            self.appearance.confirm_delete = Some(id.to_owned());
            cx.notify();
            return;
        }
        self.appearance.confirm_delete = None;
        self.act(cx, |store| {
            let themes: Vec<Value> = store
                .ui
                .custom_themes
                .iter()
                .filter(|t| t.get("id").and_then(Value::as_str) != Some(id))
                .cloned()
                .collect();
            let selected = store.ui.theme_id == id;
            store.save_pref("customThemes", Value::Array(themes), false);
            if selected {
                store.save_pref("themeId", palettes::default_id().into(), false);
            }
            let message = store.trv("theme.deleted", &[("name", name)]);
            store.toast_info(message);
        });
    }

    fn import_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(10)
                .placeholder(
                    "{\n  \"version\": 1,\n  \"name\": \"…\",\n  \"colors\": { \"canvas\": \"#faf7f0\", \"text\": \"#2b2723\", \"accent\": \"#c96442\" }\n}",
                )
        });
        text.update(cx, |input, cx| input.focus(window, cx));
        let model = self.model.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let store = &model.read(cx).store;
            let raw = text.read(cx).value().to_string();
            let parsed =
                (!raw.trim().is_empty()).then(|| edit::parse_json(&raw, edit::new_id(now_ms())));
            let error = match &parsed {
                Some(Err(error)) => Some(import_message(store, error)),
                _ => None,
            };
            let (theme, ignored) = parsed
                .and_then(Result::ok)
                .map_or((None, Vec::new()), |(theme, ignored)| {
                    (Some(theme), ignored)
                });
            let mut warnings = Vec::new();
            if !ignored.is_empty() {
                let keys = ignored.join(", ");
                warnings.push(store.trv("theme.ignoredColors", &[("keys", &keys)]));
            }
            if let Some(ratio) = theme.as_ref().and_then(hard_to_read) {
                warnings.push(low_contrast(store, ratio));
            }
            let warned = theme::color(cx, "warningForeground");
            let warned_surface = theme::color(cx, "warningSurface");
            let (title, hint) = (store.tr("theme.importTitle"), store.tr("theme.importHint"));
            let (choose, cancel, submit) = (
                store.tr("theme.importFile"),
                store.tr("common.cancel"),
                store.tr("theme.importSubmit"),
            );
            let muted = theme::color(cx, "mutedForeground");
            let failed = theme::color(cx, "errorForeground");
            let file_target = text.clone();
            let model_after = model.clone();
            dialogs::frame(dialog).title(title).w(px(512.)).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(div().text_sm().text_color(muted).child(hint))
                    .child(Textarea::new(&text))
                    .when_some(error, |d, error| {
                        d.child(div().text_xs().text_color(failed).child(error))
                    })
                    .children(warnings.into_iter().map(|warning| {
                        div()
                            .flex()
                            .gap(px(6.))
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(warned_surface)
                            .text_xs()
                            .text_color(warned)
                            .child(widgets::icon("triangle-alert", 14., warned))
                            .child(div().flex_1().min_w_0().child(warning))
                    }))
                    .child(
                        dialogs::footer(cx)
                            .items_center()
                            .child(
                                Button::new("import-file")
                                    .outline()
                                    .small()
                                    .icon(widgets::lucide("file-up"))
                                    .label(choose)
                                    .on_click(move |_, window, cx| {
                                        read_file_into(file_target.clone(), window, cx)
                                    }),
                            )
                            .child(div().flex_1())
                            .child(
                                Button::new("import-cancel")
                                    .ghost()
                                    .small()
                                    .label(cancel)
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("import-submit")
                                    .primary()
                                    .small()
                                    .label(submit)
                                    .disabled(theme.is_none())
                                    .on_click(move |_, window, cx| {
                                        let Some(theme) = &theme else {
                                            return;
                                        };
                                        window.close_dialog(cx);
                                        model_after.update(cx, |model, cx| {
                                            model.act(cx, |store| {
                                                save_theme(store, theme);
                                                let message = store.trv(
                                                    "theme.imported",
                                                    &[("name", &theme.name)],
                                                );
                                                store.toast_success(message);
                                            })
                                        });
                                    }),
                            ),
                    ),
            )
        });
    }

    fn build_fonts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.appearance.fonts.is_some() {
            return;
        }
        let store = &self.model.read(cx).store;
        let default: SharedString = store.tr("settings.fontScale.default").into();
        let (sans, mono) = (store.ui.font_sans.clone(), store.ui.font_mono.clone());
        let text = cx.text_system().clone();
        let mut names = text.all_font_names();
        // Hidden system families are not offered.
        names.retain(|name| !name.starts_with('.') && !name.starts_with('@'));
        names.sort_by_key(|name| name.to_lowercase());
        names.dedup_by_key(|name| name.to_lowercase());
        // Nor are those that hold only symbols, which no interface can be read in.
        let (interface, code) = (sans.clone(), mono.clone());
        names.retain(|name| {
            let id = text.resolve_font(&font(SharedString::from(name.clone())));
            *name == interface || *name == code || readable(&text, id)
        });
        let fixed: Vec<String> = names
            .iter()
            .filter(|name| {
                let id = text.resolve_font(&font(SharedString::from((*name).clone())));
                let width = |ch| text.advance(id, px(16.), ch).map(|size| size.width).ok();
                width('i').is_some() && width('i') == width('W')
            })
            .cloned()
            .collect();
        let build =
            |names: &[String], selected: &str, window: &mut Window, cx: &mut Context<Self>| {
                let mut items = vec![Family {
                    value: SharedString::default(),
                    label: default.clone(),
                }];
                items.extend(names.iter().map(|name| Family {
                    value: name.clone().into(),
                    label: name.clone().into(),
                }));
                let at = items
                    .iter()
                    .position(|item| item.value.as_ref() == selected)
                    .map(IndexPath::new);
                cx.new(|cx| {
                    SelectState::new(SearchableVec::new(items), at, window, cx).searchable(true)
                })
            };
        let interface = build(&names, &sans, window, cx);
        let code = build(&fixed, &mono, window, cx);
        let subscriptions = [(&interface, "fontSans"), (&code, "fontMono")].map(|(state, key)| {
            cx.subscribe_in(
                state,
                window,
                move |this, _, event: &SelectEvent<SearchableVec<Family>>, _, cx| {
                    let SelectEvent::Confirm(Some(value)) = event else {
                        return;
                    };
                    this.pref(key, value.to_string(), cx);
                },
            )
        });
        self.appearance.fonts = Some(Fonts {
            interface,
            mono: code,
            _subscriptions: subscriptions,
        });
    }

    pub(super) fn commit_font_size(
        &mut self,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Full-width digits and the marks other keyboards use for a decimal point.
        let ascii: String = value
            .trim()
            .chars()
            .map(|c| match c {
                '０'..='９' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
                '，' | '．' | ',' => '.',
                other => other,
            })
            .collect();
        let size = ascii.parse::<f64>().ok().and_then(clamp_chat_font_size);
        if let Some(size) = size {
            self.set_font_size(size, cx);
        }
        let current = self.model.read(cx).store.ui.chat_font_size;
        self.reset_field("font-size", current.to_string(), window, cx);
    }

    fn set_font_size(&mut self, size: f64, cx: &mut Context<Self>) {
        match font_scale_for_size(size) {
            Some(scale) => {
                self.pref("fontScale", scale, cx);
                self.pref("chatFontSize", Value::Null, cx);
            }
            None => self.pref("chatFontSize", json!(size), cx),
        }
    }

    fn step_font_size(&mut self, step: f64, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.model.read(cx).store.ui.chat_font_size;
        if let Some(size) = clamp_chat_font_size(current + step) {
            self.set_font_size(size, cx);
            self.reset_field("font-size", size.to_string(), window, cx);
        }
    }

    pub(super) fn appearance_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.build_fonts(window, cx);
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let ui = &store.ui;
        let mode_pref = match ui.theme {
            ThemePref::Light => "light",
            ThemePref::Dark => "dark",
            ThemePref::System => "system",
        };
        let (sans_set, mono_set) = (!ui.font_sans.is_empty(), !ui.font_mono.is_empty());
        let reset_font = store.tr("composer.resetDefault");
        let font_style = match ui.font_style {
            FontStyle::Sans => "sans",
            FontStyle::Serif => "serif",
            FontStyle::Mono => "mono",
        };
        let width = match ui.chat_width {
            ChatWidth::Standard => "standard",
            ChatWidth::Wide => "wide",
            ChatWidth::Full => "full",
        };
        let size = ui.chat_font_size;
        let scale = font_scale_for_size(size).unwrap_or("");
        let (grain, wrap) = (ui.paper_grain, ui.code_wrap);
        let labels = [
            "settings.appearance",
            "settings.theme",
            "settings.themeLight",
            "settings.themeDark",
            "settings.themeSystem",
            "settings.paperGrain",
            "settings.paperGrainHint",
            "settings.readingLayout",
            "settings.fontStyle",
            "settings.fontStyleHint",
            "settings.font.sans",
            "settings.font.serif",
            "settings.font.mono",
            "settings.fontScale",
            "settings.fontScale.compact",
            "settings.fontScale.default",
            "settings.fontScale.large",
            "settings.fontScale.xlarge",
            "settings.chatWidth",
            "settings.chatWidth.standard",
            "settings.chatWidth.wide",
            "settings.chatWidth.full",
            "settings.typographyCode",
            "settings.interfaceFont",
            "settings.interfaceFontHint",
            "settings.codeFont",
            "settings.codeFontHint",
            "settings.codeWrap",
            "settings.codeWrapHint",
        ]
        .map(t);
        let [
            title,
            mode_label,
            light,
            dark,
            system,
            grain_label,
            grain_hint,
            layout_title,
            style_label,
            style_hint,
            sans,
            serif,
            mono,
            scale_label,
            compact,
            default,
            large,
            xlarge,
            width_label,
            standard,
            wide,
            full,
            code_title,
            interface_label,
            interface_hint,
            code_label,
            code_hint,
            wrap_label,
            wrap_hint,
        ] = labels;

        // A theme with one appearance wins over the Light/Dark choice; say so rather than seem
        // broken.
        let store = &self.model.read(cx).store;
        let single_mode = custom_themes(store)
            .into_iter()
            .find(|theme| theme.id == store.ui.theme_id)
            .and_then(|theme| {
                let (only, name) = match theme.appearance {
                    Appearance::Light => ("light", "settings.themeLight"),
                    Appearance::Dark => ("dark", "settings.themeDark"),
                    Appearance::Both => return None,
                };
                (only != mode_pref).then(|| {
                    let vars = [("name", theme.name.as_str()), ("mode", store.tr(name))];
                    SharedString::from(store.trv("settings.themeSingleMode", &vars))
                })
            });

        let mode_control = segmented(
            "mode",
            vec![
                ("light", light, "sun"),
                ("dark", dark, "moon"),
                ("system", system, "monitor"),
            ],
            mode_pref,
            |this, value, _, cx| this.pref("theme", value, cx),
            cx,
        );
        let gallery = self.gallery(cx);
        let grain_control = switch(
            "paper-grain",
            grain_label.clone(),
            grain,
            false,
            |this, on, cx| this.pref("paperGrain", on, cx),
            cx,
        );
        let style_control = segmented(
            "font-style",
            vec![("sans", sans), ("serif", serif), ("mono", mono)],
            font_style,
            |this, value, _, cx| this.pref("fontStyle", value, cx),
            cx,
        );
        let scale_control = segmented(
            "font-scale",
            vec![
                ("compact", compact),
                ("default", default),
                ("large", large),
                ("xlarge", xlarge),
            ],
            scale,
            |this, value, window, cx| {
                this.pref("fontScale", value, cx);
                this.pref("chatFontSize", Value::Null, cx);
                let size = this.model.read(cx).store.ui.chat_font_size;
                this.reset_field("font-size", size.to_string(), window, cx);
            },
            cx,
        );
        let size_field = self.field("font-size", size.to_string(), window, cx);
        let size_control = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(dp(8.))
            .child(scale_control)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(6.))
                    .child(
                        div()
                            .w(dp(64.))
                            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                                this.step_font_size(0.5, window, cx);
                                cx.stop_propagation();
                            }))
                            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                                this.step_font_size(-0.5, window, cx);
                                cx.stop_propagation();
                            }))
                            .child(Input::new(&size_field).aria_label(scale_label.clone())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::color(cx, "mutedForeground"))
                            .child("px"),
                    ),
            )
            .into_any_element();
        let width_control = segmented(
            "chat-width",
            vec![("standard", standard), ("wide", wide), ("full", full)],
            width,
            |this, value, _, cx| this.pref("chatWidth", value, cx),
            cx,
        );
        let wrap_control = switch(
            "code-wrap",
            wrap_label.clone(),
            wrap,
            false,
            |this, on, cx| this.pref("codeWrap", on, cx),
            cx,
        );
        let (interface_control, code_control) = match &self.appearance.fonts {
            Some(fonts) => {
                let picker = |state: &Entity<SelectState<SearchableVec<Family>>>,
                              name,
                              key: &'static str,
                              changed: bool,
                              cx: &mut Context<Self>| {
                    let list = state.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap(dp(4.))
                        .child(
                            div()
                                .w(dp(224.))
                                .child(Select::new(state).small().accessibility_label(name)),
                        )
                        .when(changed, |d| {
                            d.child(
                                widgets::icon_button_xs(key, "rotate-ccw", reset_font, cx)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        list.update(cx, |list, cx| {
                                            let first = Some(IndexPath::default());
                                            list.set_selected_index(first, window, cx)
                                        });
                                        this.pref(key, "", cx);
                                    })),
                            )
                        })
                        .into_any_element()
                };
                let (interface, code) = (fonts.interface.clone(), fonts.mono.clone());
                (
                    Some(picker(
                        &interface,
                        interface_label.clone(),
                        "fontSans",
                        sans_set,
                        cx,
                    )),
                    Some(picker(&code, code_label.clone(), "fontMono", mono_set, cx)),
                )
            }
            None => (None, None),
        };

        div()
            .flex()
            .flex_col()
            .child(section_title(title, None))
            .child(group(
                vec![row(mode_label, single_mode, Some(mode_control), cx)],
                cx,
            ))
            .child(gallery)
            .child(
                group(
                    vec![row(grain_label, Some(grain_hint), Some(grain_control), cx)],
                    cx,
                )
                .mt(dp(12.)),
            )
            .child(subtitle(layout_title, false, cx))
            .child(group(
                vec![
                    row(style_label, Some(style_hint), Some(style_control), cx),
                    row(scale_label, None, Some(size_control), cx),
                    row(width_label, None, Some(width_control), cx),
                ],
                cx,
            ))
            .child(subtitle(code_title, false, cx))
            .child(group(
                vec![
                    row(interface_label, Some(interface_hint), interface_control, cx),
                    row(code_label, Some(code_hint), code_control, cx),
                    row(wrap_label, Some(wrap_hint), Some(wrap_control), cx),
                ],
                cx,
            ))
            .into_any_element()
    }

    fn gallery(&mut self, cx: &mut Context<Self>) -> Div {
        let model = self.model.read(cx);
        let store = &model.store;
        let preferred = model.mode();
        let active = active_id(store);
        let custom = custom_themes(store);
        let (title, import, new) = (
            store.tr("settings.themes"),
            store.tr("theme.import"),
            store.tr("theme.new"),
        );
        let paper = store.tr("theme.category.paper");
        let classics = store.tr("theme.category.t3");
        let mine = store.tr("theme.category.custom");
        let built_in: Vec<(&str, String, &'static str, Tokens)> = palettes::built_in()
            .iter()
            .map(|theme| {
                let tokens = match preferred {
                    Mode::Light => theme.light.clone(),
                    Mode::Dark => theme.dark.clone(),
                };
                (
                    theme.category.as_str(),
                    theme.id.clone(),
                    store.tr(&theme.name_key),
                    tokens,
                )
            })
            .collect();
        let muted = theme::color(cx, "mutedForeground");
        let heading = div()
            .mt(dp(24.))
            .mb(dp(8.))
            .px(dp(16.))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(muted)
                    .child(title),
            )
            .child(
                div()
                    .flex()
                    .gap(dp(6.))
                    .child(
                        Button::new("theme-import")
                            .ghost()
                            .xsmall()
                            .icon(widgets::lucide("file-up"))
                            .label(import)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.import_dialog(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("theme-new")
                            .outline()
                            .xsmall()
                            .icon(widgets::lucide("plus"))
                            .label(new)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.start_new(window, cx)),
                            ),
                    ),
            );
        let grid = |title: &'static str, cards: Vec<AnyElement>| {
            div()
                .flex()
                .flex_col()
                .gap(dp(8.))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(muted)
                        .child(title),
                )
                .child(div().flex().flex_wrap().gap(dp(12.)).children(cards))
        };
        let mut sections = Vec::new();
        for (category, label) in [("paper", paper), ("t3", classics)] {
            let cards = built_in
                .iter()
                .filter(|(c, ..)| *c == category)
                .map(|(_, id, name, tokens)| {
                    let actions = vec![self.card_action(
                        format!("customize:{id}"),
                        "paintbrush",
                        "theme.customize",
                        false,
                        {
                            let id = id.clone();
                            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                                let store = &this.model.read(cx).store;
                                let Some(theme) = palettes::find_built_in(&id) else {
                                    return;
                                };
                                let name = store
                                    .trv("theme.copyName", &[("name", store.tr(&theme.name_key))]);
                                let draft =
                                    edit::from_built_in(theme, &name, edit::new_id(now_ms()));
                                this.open_editor(&format!("copy:{id}"), draft, window, cx);
                            }
                        },
                        cx,
                    )];
                    self.card(
                        id,
                        name,
                        None,
                        tokens,
                        preferred,
                        *id == active,
                        actions,
                        cx,
                    )
                })
                .collect();
            sections.push(grid(label, cards));
        }
        if !custom.is_empty() {
            let cards = custom
                .iter()
                .map(|theme| {
                    let mode = match theme.appearance {
                        Appearance::Light => Mode::Light,
                        Appearance::Dark => Mode::Dark,
                        Appearance::Both => preferred,
                    };
                    let store = &self.model.read(cx).store;
                    let single = match theme.appearance {
                        Appearance::Light => Some(store.tr("theme.lightOnly")),
                        Appearance::Dark => Some(store.tr("theme.darkOnly")),
                        Appearance::Both => None,
                    };
                    let confirming = self.appearance.confirm_delete.as_deref() == Some(&theme.id);
                    let edit_theme = theme.clone();
                    let export_theme = theme.clone();
                    let (id, name) = (theme.id.clone(), theme.name.clone());
                    let actions = vec![
                        self.card_action(
                            format!("edit:{id}"),
                            "pencil",
                            "theme.edit",
                            false,
                            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                                this.open_editor(&edit_theme.id, edit_theme.clone(), window, cx)
                            },
                            cx,
                        ),
                        self.card_action(
                            format!("export:{id}"),
                            "download",
                            "theme.export",
                            false,
                            move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    export_theme.export_json(),
                                ));
                                this.act(cx, |store| {
                                    let message = store.tr("theme.exported");
                                    store.toast_success(message);
                                });
                            },
                            cx,
                        ),
                        self.card_action(
                            format!("delete:{id}"),
                            "trash",
                            if confirming {
                                "theme.deleteConfirm"
                            } else {
                                "theme.delete"
                            },
                            confirming,
                            {
                                let id = id.clone();
                                move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                                    this.delete_theme(&id, &name, cx)
                                }
                            },
                            cx,
                        ),
                    ];
                    self.card(
                        &theme.id,
                        &theme.name,
                        single,
                        &theme.tokens(mode),
                        mode,
                        theme.id == active,
                        actions,
                        cx,
                    )
                })
                .collect();
            sections.push(grid(mine, cards));
        }
        div().flex().flex_col().child(heading).child(
            card_surface(cx)
                .flex()
                .flex_col()
                .gap(dp(20.))
                .p(dp(16.))
                .children(sections),
        )
    }

    fn card_action(
        &mut self,
        id: String,
        icon: &str,
        label: &str,
        danger: bool,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label: SharedString = self.model.read(cx).store.tr(label).into();
        let surface = if danger {
            theme::color(cx, "error")
        } else {
            theme::color(cx, "popover").opacity(0.92)
        };
        let color = if danger {
            white()
        } else {
            theme::color(cx, "mutedForeground")
        };
        let action = Rc::new(action);
        widgets::with_tooltip(
            div()
                .id(ElementId::Name(id.into()))
                .size(dp(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(dp(6.))
                .bg(surface)
                .shadow_xs()
                .cursor_pointer()
                .child(widgets::icon(icon, 14., color))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    action(this, window, cx);
                })),
            label,
        )
        .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn card(
        &mut self,
        id: &str,
        name: &str,
        single: Option<&'static str>,
        tokens: &Tokens,
        mode: Mode,
        active: bool,
        actions: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = Palette::new(tokens, mode);
        let muted = theme::color(cx, "mutedForeground");
        let ring = theme::color(cx, "ring");
        let border = theme::color(cx, "border");
        let foreground = theme::color(cx, "foreground");
        let group_name = SharedString::from(format!("theme:{id}"));
        let select = id.to_owned();
        let pinned = self.appearance.confirm_delete.as_deref() == Some(id);
        let leave = id.to_owned();
        div()
            .id(ElementId::Name(group_name.clone()))
            .group(group_name.clone())
            .relative()
            .w(dp(190.))
            .flex()
            .flex_col()
            .gap(dp(6.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.pref("themeId", select.clone(), cx)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if !hovered && this.appearance.confirm_delete.as_deref() == Some(&leave) {
                    this.appearance.confirm_delete = None;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .rounded(dp(8.))
                    .border_2()
                    .border_color(if active { ring } else { border })
                    .overflow_hidden()
                    .child(miniature(&palette)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(6.))
                    .px(dp(2.))
                    .text_xs()
                    .child(
                        div()
                            .truncate()
                            .text_color(foreground.opacity(if active { 1. } else { 0.8 }))
                            .when(active, |d| d.font_weight(FontWeight::MEDIUM))
                            .child(name.to_owned()),
                    )
                    .children(single.map(|label| div().flex_none().text_color(muted).child(label)))
                    .when(active, |d| {
                        d.child(div().ml_auto().child(widgets::icon(
                            "check",
                            14.,
                            theme::color(cx, "primary"),
                        )))
                    }),
            )
            .child(
                div()
                    .absolute()
                    .top(dp(6.))
                    .right(dp(6.))
                    .flex()
                    .gap(dp(4.))
                    .when(!pinned, |d| {
                        d.invisible()
                            .group_hover(group_name, |style| style.visible())
                    })
                    .children(actions),
            )
            .into_any_element()
    }

    /// The side panel editing a draft, over the settings page.
    pub(super) fn editor_panel(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editor = self.appearance.editor.as_ref()?;
        let store = &self.model.read(cx).store;
        let t = |key: &str| SharedString::from(store.tr(key));
        let mode = editor.mode();
        let seed = editor.draft.seed(mode);
        let tokens = editor.draft.tokens(mode);
        let appearance = editor.draft.appearance;
        let variant = editor.variant;
        let name = editor.name.clone();
        let accents: Vec<(String, SharedString)> = ACCENTS
            .iter()
            .map(|(id, hex)| (accent_for(hex, mode), t(&format!("theme.accent.{id}"))))
            .collect();
        let rows: Vec<(
            SharedString,
            Entity<InputState>,
            Entity<ColorPickerState>,
            bool,
        )> = editor
            .colors
            .iter()
            .map(|row| {
                let valid = edit::is_safe_color(row.text.read(cx).value().trim());
                (
                    t(&format!("theme.role.{}", row.role)),
                    row.text.clone(),
                    row.picker.clone(),
                    valid,
                )
            })
            .collect();
        let ratio = edit::low_contrast_ratio(&tokens)
            .map(|ratio| SharedString::from(low_contrast(store, ratio)));
        let labels = [
            "theme.editor.title",
            "theme.editor.hint",
            "theme.editor.name",
            "theme.editor.appearance",
            "settings.themeLight",
            "settings.themeDark",
            "theme.editor.both",
            "theme.editor.variant",
            "theme.editor.accents",
            "theme.editor.colors",
            "theme.editor.copyJson",
            "common.cancel",
            "common.save",
            "theme.editor.invalidColor",
        ]
        .map(t);
        let [
            title,
            hint,
            name_label,
            appearance_label,
            light,
            dark,
            both,
            variant_label,
            accents_label,
            colors_label,
            copy,
            cancel,
            save,
            invalid,
        ] = labels;
        let muted = theme::color(cx, "mutedForeground");
        let border = theme::color(cx, "border");
        let ring = theme::color(cx, "ring");
        let foreground = theme::color(cx, "foreground");
        let caption = |text: SharedString| {
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted)
                .child(text)
        };
        let appearance_control = segmented_wide(
            "editor-appearance",
            vec![
                ("light", light.clone()),
                ("dark", dark.clone()),
                ("both", both),
            ],
            appearance.name(),
            |this, value, window, cx| {
                if let (Some(editor), Some(appearance)) =
                    (&mut this.appearance.editor, Appearance::parse(value))
                {
                    editor.draft.appearance = appearance;
                    this.build_colors(window, cx);
                }
            },
            cx,
        );
        let variant_control = (appearance == Appearance::Both).then(|| {
            segmented(
                "editor-variant",
                vec![("light", light), ("dark", dark)],
                variant.name(),
                |this, value, window, cx| {
                    if let Some(editor) = &mut this.appearance.editor {
                        editor.variant = if value == "dark" {
                            Mode::Dark
                        } else {
                            Mode::Light
                        };
                        this.build_colors(window, cx);
                    }
                },
                cx,
            )
        });
        let current_accent = seed.get("primary").and_then(|v| edit::resolve_hex(v));
        let swatches: Vec<AnyElement> = accents
            .into_iter()
            .enumerate()
            .map(|(index, (color, label))| {
                let selected = current_accent.as_deref() == Some(color.as_str());
                let fill = hsla(&color);
                widgets::with_tooltip(
                    div()
                        .id(("accent", index))
                        .size(dp(24.))
                        .rounded_full()
                        .border_2()
                        .border_color(if selected {
                            ring
                        } else {
                            foreground.opacity(0.15)
                        })
                        .bg(fill)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_color("primary", &color, window, cx);
                            this.sync_color("primary", window, cx);
                        })),
                    label,
                )
                .into_any_element()
            })
            .collect();
        let failed = theme::color(cx, "error");
        let fields: Vec<AnyElement> = rows
            .into_iter()
            .map(|(label, text, picker, valid)| {
                div()
                    .flex()
                    .items_center()
                    .gap(dp(12.))
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(label))
                    .child(ColorPicker::new(&picker).small())
                    .child(
                        div()
                            .w(dp(112.))
                            .rounded(dp(8.))
                            .when(!valid, |d| d.border_1().border_color(failed.opacity(0.6)))
                            .child(Input::new(&text).small()),
                    )
                    .when(!valid, |d| {
                        d.child(widgets::with_tooltip(
                            div()
                                .id(("invalid-color", text.entity_id()))
                                .child(widgets::icon("triangle-alert", 14., failed)),
                            invalid.clone(),
                        ))
                    })
                    .into_any_element()
            })
            .collect();
        let warning = theme::color(cx, "warningForeground");
        let body = div()
            .id("theme-editor-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(dp(16.))
            .p(dp(16.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(dp(6.))
                    .child(caption(name_label))
                    .child(Input::new(&name)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(dp(6.))
                    .child(caption(appearance_label))
                    .child(appearance_control),
            )
            .children(variant_control.map(|control| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(caption(variant_label))
                    .child(control)
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(dp(8.))
                    .child(caption(accents_label))
                    .child(div().flex().flex_wrap().gap(dp(8.)).children(swatches)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(dp(10.))
                    .child(caption(colors_label))
                    .children(fields)
                    .children(ratio.map(|text| {
                        div()
                            .flex()
                            .gap(dp(6.))
                            .px(dp(8.))
                            .py(dp(6.))
                            .rounded(dp(6.))
                            .bg(theme::color(cx, "warningSurface"))
                            .text_xs()
                            .text_color(warning)
                            .child(widgets::icon("triangle-alert", 14., warning))
                            .child(div().flex_1().child(text))
                    })),
            );
        Some(
            div()
                .absolute()
                .top(dp(56.))
                .right(dp(12.))
                .bottom(dp(12.))
                .w(dp(368.))
                .occlude()
                .flex()
                .flex_col()
                .rounded(dp(16.))
                .border_1()
                .border_color(border)
                .bg(theme::color(cx, "popover"))
                .shadow_lg()
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(dp(12.))
                        .px(dp(16.))
                        .py(dp(12.))
                        .border_b_1()
                        .border_color(border)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .mt(dp(2.))
                                        .whitespace_normal()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(hint),
                                ),
                        )
                        .child(
                            widgets::icon_button_xs("editor-close", "x", cancel.clone(), cx)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_editor(Some(window), cx)
                                })),
                        ),
                )
                .child(body)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(dp(8.))
                        .px(dp(16.))
                        .py(dp(12.))
                        .border_t_1()
                        .border_color(border)
                        .child(
                            Button::new("editor-copy")
                                .ghost()
                                .small()
                                .icon(widgets::lucide("copy"))
                                .label(copy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let Some(theme) = this.finished_draft(cx) else {
                                        return;
                                    };
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        theme.export_json(),
                                    ));
                                    this.act(cx, |store| {
                                        let message = store.tr("theme.exported");
                                        store.toast_success(message);
                                    });
                                })),
                        )
                        .child(div().flex_1())
                        .child(
                            Button::new("editor-cancel")
                                .ghost()
                                .small()
                                .label(cancel)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.cancel_editor(window, cx)
                                })),
                        )
                        .child(
                            Button::new("editor-save")
                                .primary()
                                .small()
                                .label(save)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.save_draft(window, cx)),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

fn read_file_into(target: Entity<TextareaState>, window: &mut Window, cx: &mut App) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(mut paths))) = chosen.await else {
            return;
        };
        let Some(path) = paths.pop() else {
            return;
        };
        let read = cx
            .background_spawn(async move {
                // Theme files are tiny; anything large is not one.
                let small = std::fs::metadata(&path).is_ok_and(|m| m.len() <= 512 * 1024);
                small.then(|| std::fs::read_to_string(path).ok()).flatten()
            })
            .await;
        if let Some(text) = read {
            let _ = handle.update(cx, |_, window, cx| {
                target.update(cx, |input, cx| input.set_value(text, window, cx));
            });
        }
    })
    .detach();
}

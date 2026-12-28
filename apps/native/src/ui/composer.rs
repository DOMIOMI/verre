//! The message box: draft, attachments, `/` and `@` menus, session settings, send and stop.

use std::{collections::HashMap, path::Path, sync::Arc, time::Duration};

use gpui_kit::base::input::{Enter, Escape, IndentInline, MoveDown, MoveUp};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{InputEvent, Textarea, TextareaState},
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    spinner::Spinner,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    composer::{
        Choice, choices, command_query, enter_sends, leaving_command, matching_commands,
        mention_query, option_text, partition, unlisted_command,
    },
    format::{basename, relative_to_cwd, tokens},
    store::{AttachmentSource, DraftNotice, SendKind, Stage},
};
use verre_proto::{
    ConfigCategory, ConfigOption, ContentBlock, SlashCommand, ThreadStatus, rpc::FsFindResult,
};

use super::widgets::dp;
use super::{lightbox, rows, widgets};
use crate::{
    model::{Model, ModelEvent},
    theme,
};

const IMAGE_LIMIT: u64 = 20 * 1024 * 1024;
const MESSAGE_LIMIT: u64 = 24 * 1024 * 1024;

/// Windows puts a screenshot on the clipboard as a bitmap, which agents do not take; a
/// browser's paste always hands over a PNG instead, so the native box matches that.
fn bmp_to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let decoded = image::load_from_memory_with_format(bytes, image::ImageFormat::Bmp).ok()?;
    let mut png = Vec::new();
    decoded
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(png)
}

/// What the box writes to and how it sends.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub key: String,
    pub kind: SendKind,
    /// Set for an existing thread: stop, queue and settings apply to it.
    pub thread: Option<String>,
    pub cwd: Option<String>,
    pub agent_id: String,
    pub agent_name: String,
    pub options: Vec<ConfigOption>,
    pub commands: Vec<SlashCommand>,
    /// Why sending is not possible right now.
    pub blocked: Option<String>,
    pub read_only: bool,
}

pub enum ComposerEvent {
    /// A setting chosen for a thread that does not exist yet.
    Option { id: String, value: String },
}

#[derive(Clone)]
enum MenuRow {
    Command(SlashCommand),
    File(String),
}

impl MenuRow {
    fn key(&self) -> String {
        match self {
            MenuRow::Command(c) => format!("/{}", c.name),
            MenuRow::File(path) => format!("@{path}"),
        }
    }
}

struct Menu {
    /// Byte range of the token being completed.
    start: usize,
    end: usize,
    mention: bool,
    query: String,
    rows: Vec<MenuRow>,
    selected: usize,
}

pub struct Composer {
    model: Entity<Model>,
    spec: Spec,
    pub input: Entity<TextareaState>,
    /// The text the box and the store last agreed on.
    synced: String,
    menu: Option<Menu>,
    search: Option<Task<()>>,
    files: (String, String, Vec<String>),
    previews: HashMap<u64, Arc<Image>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Composer {
    pub fn new(
        model: Entity<Model>,
        spec: Spec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 12)
                .placeholder(placeholder(model.read(cx), &spec))
        });
        let subscriptions =
            vec![
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::Change => this.changed(window, cx),
                        InputEvent::Blur => this.close_menu_later(cx),
                        _ => {}
                    }
                }),
                cx.observe_in(&model, window, |this, _, window, cx| this.sync(window, cx)),
                cx.subscribe_in(&model, window, |this, _, event, window, cx| {
                    if let ModelEvent::FocusComposer(key) = event
                        && *key == this.spec.key
                    {
                        this.focus(window, cx);
                    }
                }),
            ];
        let mut this = Self {
            model,
            spec,
            input,
            synced: String::new(),
            menu: None,
            search: None,
            files: Default::default(),
            previews: HashMap::new(),
            _subscriptions: subscriptions,
        };
        this.sync(window, cx);
        this
    }

    pub fn set_spec(&mut self, spec: Spec, window: &mut Window, cx: &mut Context<Self>) {
        if spec == self.spec {
            return;
        }
        let key_changed = spec.key != self.spec.key;
        let placeholder = placeholder(self.model.read(cx), &spec);
        self.spec = spec;
        self.input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
        if key_changed {
            self.menu = None;
            self.synced = "\u{0}".into();
            self.sync(window, cx);
        }
        cx.notify();
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
            let end = input.text().len();
            input.set_selected_range(end..end, cx);
        });
    }

    /// Puts a block such as a quote at the caret, on lines of its own.
    pub fn insert_block(&mut self, block: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        let range = input.selected_range();
        let (text, caret) =
            verre_client::quote::insert_block(&input.value(), range.start, range.end, block);
        self.input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.set_selected_range(caret..caret, cx);
            input.focus(window, cx);
        });
        self.changed(window, cx);
    }

    fn draft_text(&self, cx: &App) -> String {
        self.model
            .read(cx)
            .store
            .drafts
            .get(&self.spec.key)
            .map(|d| d.text.clone())
            .unwrap_or_default()
    }

    /// Takes over changes the store made: a sent draft, a restored message.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.draft_text(cx);
        if text != self.synced {
            self.synced = text.clone();
            self.input.update(cx, |input, cx| {
                let end = text.len();
                input.set_value(text, window, cx);
                // As a browser does when a box's value is replaced: the caret goes to the end.
                input.set_selected_range(end..end, cx);
            });
        }
        cx.notify();
    }

    fn changed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let value = self.input.read(cx).value().to_string();
        if value == self.synced {
            return;
        }
        self.synced = value.clone();
        let key = self.spec.key.clone();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.update_draft(&key, |draft| draft.text = value)
            })
        });
        self.update_menu(cx);
    }

    fn update_menu(&mut self, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        let cursor = input.cursor().min(input.value().len());
        let value = input.value().to_string();
        let Some(before) = value.get(..cursor) else {
            self.menu = None;
            return cx.notify();
        };
        let previous = self.menu.take();
        let selected_key = previous
            .as_ref()
            .and_then(|m| m.rows.get(m.selected))
            .map(MenuRow::key);
        let menu = if let Some(query) = command_query(before) {
            let rows: Vec<MenuRow> = matching_commands(&self.spec.commands, query)
                .into_iter()
                .cloned()
                .map(MenuRow::Command)
                .collect();
            Some(Menu {
                start: 0,
                end: cursor,
                mention: false,
                query: query.to_owned(),
                rows,
                selected: 0,
            })
        } else if let Some((at, query)) =
            mention_query(before).filter(|_| self.spec.cwd.is_some() && !self.spec.read_only)
        {
            self.search_files(query.to_owned(), cx);
            let rows = self
                .kept_files(query)
                .into_iter()
                .map(MenuRow::File)
                .collect();
            Some(Menu {
                start: at,
                end: cursor,
                mention: true,
                query: query.to_owned(),
                rows,
                selected: 0,
            })
        } else {
            None
        };
        self.menu = menu.map(|mut menu| {
            let same = previous
                .as_ref()
                .is_some_and(|p| p.mention == menu.mention && p.query == menu.query);
            if same && let Some(key) = &selected_key {
                menu.selected = menu.rows.iter().position(|r| r.key() == *key).unwrap_or(0);
            }
            menu
        });
        cx.notify();
    }

    /// Results of the last search that still match, while the next one runs.
    fn kept_files(&self, query: &str) -> Vec<String> {
        let (cwd, _, files) = &self.files;
        if Some(cwd) != self.spec.cwd.as_ref() {
            return Vec::new();
        }
        let needle: Vec<char> = query.to_lowercase().replace('\\', "/").chars().collect();
        files
            .iter()
            .filter(|path| {
                let mut at = 0;
                for c in path.to_lowercase().replace('\\', "/").chars() {
                    if needle.get(at) == Some(&c) {
                        at += 1;
                    }
                }
                at == needle.len()
            })
            .cloned()
            .collect()
    }

    fn search_files(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(cwd) = self.spec.cwd.clone() else {
            return;
        };
        if self.files.0 == cwd && self.files.1 == query {
            return;
        }
        let model = self.model.clone();
        self.search = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let receiver = model.update(cx, |model, cx| {
                model.ask::<FsFindResult>(
                    cx,
                    "fs.find",
                    serde_json::json!({"cwd": cwd, "query": query, "limit": 30}),
                )
            });
            let Ok(Ok(result)) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.files = (cwd, query, result.paths);
                this.update_menu(cx);
            });
        }));
    }

    fn close_menu_later(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.menu = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn accept(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        let Some(row) = menu.rows.get(row).cloned() else {
            return;
        };
        let value = self.input.read(cx).value().to_string();
        let (insert, mentioned) = match &row {
            MenuRow::Command(command) => (format!("/{} ", command.name), None),
            MenuRow::File(path) => (format!("@{path} "), Some(path.clone())),
        };
        let tail = value.get(menu.end..).unwrap_or_default();
        let tail = tail.strip_prefix(' ').unwrap_or(tail);
        let next = format!("{}{insert}{tail}", &value[..menu.start]);
        let caret = menu.start + insert.len();
        self.synced = next.clone();
        let key = self.spec.key.clone();
        let text = next.clone();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.update_draft(&key, |draft| {
                    draft.text = text;
                    if let Some(path) = mentioned
                        && !draft.mentioned.contains(&path)
                    {
                        draft.mentioned.push(path);
                    }
                })
            })
        });
        self.input.update(cx, |input, cx| {
            input.set_value(next, window, cx);
            input.set_selected_range(caret..caret, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.menu.as_mut().filter(|m| !m.rows.is_empty()) else {
            return false;
        };
        let len = menu.rows.len() as isize;
        menu.selected = (menu.selected as isize + delta).rem_euclid(len) as usize;
        cx.notify();
        true
    }

    fn sending(&self, cx: &App) -> bool {
        self.model.read(cx).store.is_sending(&self.spec.key)
    }

    fn can_send(&self, cx: &App) -> bool {
        let store = &self.model.read(cx).store;
        let draft = store.drafts.get(&self.spec.key);
        let has_content =
            draft.is_some_and(|d| !d.text.trim().is_empty() || !d.attachments.is_empty());
        let leaving =
            draft.is_some_and(|d| leaving_command(&d.text, &self.spec.commands).is_some());
        has_content
            && !self.spec.read_only
            && self.spec.blocked.is_none()
            && !leaving
            && !store.is_sending(&self.spec.key)
    }

    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_send(cx) {
            return;
        }
        let key = self.spec.key.clone();
        let text = self.draft_text(cx);
        if let Some(thread) = self.spec.thread.clone() {
            let side = text
                .strip_prefix("/btw")
                .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
                .map(str::trim)
                .filter(|_| self.spec.commands.iter().any(|c| c.name == "btw"))
                .filter(|_| self.model.read(cx).store.can_ask_side(&thread));
            if let Some(question) = side.map(str::to_owned) {
                let has_images = self
                    .model
                    .read(cx)
                    .store
                    .drafts
                    .get(&key)
                    .is_some_and(|d| !d.attachments.is_empty());
                self.model.update(cx, |model, cx| {
                    model.act(cx, |store| {
                        if has_images {
                            let message = store.tr("side.textOnly");
                            store.toast_error(message);
                            return;
                        }
                        store.update_draft(&key, |draft| draft.text.clear());
                        store.open_drawer(verre_client::store::RightDrawer::Side);
                        if !question.is_empty() {
                            store.ask_side(&thread, &question);
                        }
                    })
                });
                return;
            }
        }
        let kind = self.spec.kind.clone();
        self.menu = None;
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| store.send_draft(&key, kind))
        });
        self.sync(window, cx);
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(thread) = self.spec.thread.clone() else {
            return;
        };
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| store.interrupt(&thread))
        });
    }

    // --- attachments ----------------------------------------------------------------------------

    fn takes_images(&self, cx: &App) -> bool {
        self.model
            .read(cx)
            .store
            .agents
            .iter()
            .find(|a| a.id == self.spec.agent_id)
            .is_none_or(|a| a.capabilities.image_input)
    }

    /// Adds in-memory images, enforcing the per-image and per-message limits.
    fn add_images(&mut self, images: Vec<(String, u64, AttachmentSource)>, cx: &mut Context<Self>) {
        if images.is_empty() || self.spec.read_only {
            return;
        }
        if !self.takes_images(cx) {
            let name = self.spec.agent_name.clone();
            self.model.update(cx, |model, cx| {
                model.act(cx, |store| {
                    let message = store.trv("composer.noImages", &[("agent", &name)]);
                    store.toast_error(message);
                })
            });
            return;
        }
        let key = self.spec.key.clone();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                let mut total: u64 = store
                    .drafts
                    .get(&key)
                    .map_or(0, |d| d.attachments.iter().map(|a| a.size).sum());
                let mut kept = Vec::new();
                let mut over = false;
                for (mime, size, source) in images {
                    if size > IMAGE_LIMIT || total + size > MESSAGE_LIMIT {
                        over = true;
                        continue;
                    }
                    total += size;
                    kept.push((mime, size, source));
                }
                if over {
                    let message = store.tr("composer.imageTooLarge");
                    store.toast_error(message);
                }
                if !kept.is_empty() {
                    store.attach_images(&key, kept);
                }
            })
        });
    }

    /// Image files are uploaded; anything else is mentioned by path.
    pub fn add_paths(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        if self.spec.read_only {
            return;
        }
        let takes = self.takes_images(cx);
        let mut images = Vec::new();
        let mut mentions = Vec::new();
        for path in paths {
            let mime = mime_of(&path);
            match mime.filter(|_| takes) {
                Some(mime) => {
                    let size = std::fs::metadata(&path).map_or(0, |m| m.len());
                    images.push((mime.to_owned(), size, AttachmentSource::Path(path)));
                }
                None => mentions.push(path.to_string_lossy().into_owned()),
            }
        }
        self.add_images(images, cx);
        if mentions.is_empty() {
            return;
        }
        let cwd = self.spec.cwd.clone().unwrap_or_default();
        let key = self.spec.key.clone();
        self.model.update(cx, |model, cx| {
            model.act(cx, |store| {
                store.update_draft(&key, |draft| {
                    for path in mentions {
                        let path = relative_to_cwd(&path, &cwd);
                        if !draft.text.is_empty() && !draft.text.ends_with(char::is_whitespace) {
                            draft.text.push(' ');
                        }
                        draft.text.push('@');
                        draft.text.push_str(&path);
                        draft.text.push(' ');
                        if !draft.mentioned.contains(&path) {
                            draft.mentioned.push(path);
                        }
                    }
                })
            })
        });
    }

    /// Takes images and files from the clipboard; false lets the text paste happen.
    fn paste(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let mut images = Vec::new();
        let mut paths = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    // Windows puts a screenshot on the clipboard as a bitmap, which agents
                    // do not take; a browser's paste always hands over a PNG instead.
                    let (mime, bytes) = match image.format {
                        ImageFormat::Bmp => match bmp_to_png(&image.bytes) {
                            Some(png) => ("image/png".to_owned(), png),
                            None => continue,
                        },
                        format => (format.mime_type().to_owned(), image.bytes.clone()),
                    };
                    images.push((
                        mime,
                        bytes.len() as u64,
                        AttachmentSource::Bytes(bytes.into()),
                    ));
                }
                ClipboardEntry::ExternalPaths(external) => {
                    paths.extend(external.paths().iter().cloned());
                }
                ClipboardEntry::String(_) => {}
            }
        }
        if images.is_empty() && paths.is_empty() {
            return false;
        }
        self.add_images(images, cx);
        if !paths.is_empty() {
            self.add_paths(paths, cx);
        }
        true
    }

    fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let _ = this.update(cx, |this, cx| this.add_paths(paths, cx));
            }
        })
        .detach();
    }

    fn preview(&mut self, id: u64, mime: &str, cx: &mut Context<Self>) -> Option<Arc<Image>> {
        if let Some(image) = self.previews.get(&id) {
            return Some(image.clone());
        }
        let format = match mime {
            "image/png" => ImageFormat::Png,
            "image/jpeg" => ImageFormat::Jpeg,
            "image/gif" => ImageFormat::Gif,
            "image/webp" => ImageFormat::Webp,
            _ => return None,
        };
        let source = self.model.read(cx).store.attachment_source(id).cloned();
        match source {
            Some(AttachmentSource::Bytes(bytes)) => {
                let image = Arc::new(Image::from_bytes(format, bytes.to_vec()));
                self.previews.insert(id, image.clone());
                Some(image)
            }
            Some(AttachmentSource::Path(path)) => {
                let bytes = std::fs::read(path).ok()?;
                let image = Arc::new(Image::from_bytes(format, bytes));
                self.previews.insert(id, image.clone());
                Some(image)
            }
            None => {
                let model = self.model.clone();
                cx.defer(move |cx| {
                    model.update(cx, |model, cx| {
                        model.act(cx, |store| store.load_attachment(id))
                    });
                });
                None
            }
        }
    }

    // --- rendering ------------------------------------------------------------------------------

    fn set_option(&mut self, id: String, value: String, cx: &mut Context<Self>) {
        match self.spec.thread.clone() {
            Some(thread) => self.model.update(cx, |model, cx| {
                model.act(cx, |store| {
                    let option = store
                        .open
                        .get(&thread)
                        .and_then(|t| t.options.iter().find(|o| o.id == id).cloned());
                    let chosen = value.clone();
                    let (thread_id, option_id) = (thread.clone(), id.clone());
                    store.set_option(&thread_id, &option_id, &chosen, move |store, applied| {
                        if let (true, Some(option)) = (applied, option) {
                            remember_option(store, &thread, &option, &value);
                        }
                    });
                })
            }),
            None => cx.emit(ComposerEvent::Option { id, value }),
        }
    }

    fn option_button(&mut self, option: &ConfigOption, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.model.read(cx).store.language();
        let list = choices(option, locale);
        let current = list.iter().find(|c| c.value == option.current_value);
        let name = option_text(locale, &option.name);
        let label = current.map_or_else(|| name.clone(), |c| c.label.clone());
        let danger = current.is_some_and(|c| c.danger);
        let tooltip = match current {
            Some(choice) => match &choice.description {
                Some(description) => format!("{name}: {} — {description}", choice.label),
                None => format!("{name}: {}", choice.label),
            },
            None => name.clone(),
        };
        let icon = match option.category {
            ConfigCategory::Model => None,
            ConfigCategory::ThoughtLevel => Some("brain"),
            ConfigCategory::Mode => Some("shield"),
            ConfigCategory::Other => Some("sliders-horizontal"),
        };
        let icon = if danger { Some("shield-off") } else { icon };
        let entity = cx.entity();
        let id = option.id.clone();
        let value = option.current_value.clone();
        let button = Button::new(SharedString::from(format!("option:{}", option.id)))
            .ghost()
            .xsmall()
            .label(label)
            .when_some(icon, |b, icon| b.icon(widgets::lucide(icon)))
            .when(danger, |b| {
                b.text_color(theme::color(cx, "warningForeground"))
            })
            .tooltip(tooltip)
            .dropdown_caret(true);
        button.dropdown_menu(move |menu, _, cx| option_menu(menu, &entity, &id, &value, &list, cx))
    }

    fn more_button(&mut self, rest: Vec<ConfigOption>, cx: &mut Context<Self>) -> impl IntoElement {
        let store = &self.model.read(cx).store;
        let locale = store.language();
        let label = store.tr("composer.moreOptions");
        let entity = cx.entity();
        widgets::icon_button("more-options", "sliders-horizontal", label)
            .xsmall()
            .dropdown_menu(move |menu, window, cx| {
                let mut menu = menu.min_w(px(240.)).scrollable(true).max_h(px(420.));
                for (index, option) in rest.iter().enumerate() {
                    if index > 0 {
                        menu = menu.separator();
                    }
                    menu = menu.label(option_text(locale, &option.name));
                    let list = choices(option, locale);
                    let _ = window;
                    menu = option_menu(menu, &entity, &option.id, &option.current_value, &list, cx);
                }
                menu
            })
    }

    fn add_menu(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let store = &self.model.read(cx).store;
        let attach = store.tr("composer.attach");
        let mention = store.tr("composer.mentionFile");
        let command = store.tr("composer.slashCommand");
        let has_cwd = self.spec.cwd.is_some();
        let has_commands = !self.spec.commands.is_empty();
        let entity = cx.entity();
        widgets::icon_button("composer-add", "plus", attach)
            .xsmall()
            .disabled(self.spec.read_only)
            .dropdown_menu(move |menu, _, _| {
                let attach_entity = entity.clone();
                let mut menu = menu.item(
                    PopupMenuItem::new(attach)
                        .icon(widgets::lucide("image-plus"))
                        .on_click(move |_, window, cx| {
                            attach_entity.update(cx, |this, cx| this.pick_files(window, cx))
                        }),
                );
                for (show, label, icon, prefix) in [
                    (has_cwd, mention, "at-sign", "@"),
                    (has_commands, command, "slash", "/"),
                ] {
                    if !show {
                        continue;
                    }
                    let entity = entity.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .icon(widgets::lucide(icon))
                            .on_click(move |_, window, cx| {
                                entity
                                    .update(cx, |this, cx| this.insert_trigger(prefix, window, cx))
                            }),
                    );
                }
                menu
            })
    }

    fn insert_trigger(&mut self, prefix: &str, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.input.read(cx).value().to_string();
        let cursor = self.input.read(cx).cursor().min(value.len());
        let (next, caret) = if prefix == "/" {
            if value.starts_with('/') {
                let end = value.find(char::is_whitespace).unwrap_or(value.len());
                (value.clone(), end)
            } else {
                (format!("/{value}"), 1)
            }
        } else {
            let before = &value[..cursor];
            let space = if before.is_empty() || before.ends_with(char::is_whitespace) {
                ""
            } else {
                " "
            };
            (
                format!("{before}{space}@{}", &value[cursor..]),
                cursor + space.len() + 1,
            )
        };
        self.input.update(cx, |input, cx| {
            input.set_value(next, window, cx);
            input.set_selected_range(caret..caret, cx);
            input.focus(window, cx);
        });
        self.changed(window, cx);
        self.update_menu(cx);
    }

    fn usage_chip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let model = self.model.read(cx);
        let store = &model.store;
        if !store.ui.composer_show_context {
            return None;
        }
        let thread = store.open.get(self.spec.thread.as_deref()?)?;
        let usage = thread.usage.last_turn.as_ref()?;
        let (percent, counts) = match (usage.context_used, usage.context_window) {
            (Some(used), Some(window)) if window > 0 => (
                ((used as f64 / window as f64) * 100.0).round().min(100.0) as u64,
                Some((used, window)),
            ),
            _ => (u64::from(usage.context_percent?), None),
        };
        let role = if percent >= 90 {
            "errorForeground"
        } else if percent >= 80 {
            "warningForeground"
        } else {
            "mutedForeground"
        };
        let summary = store.trv("composer.contextUsed", &[("n", &percent.to_string())]);
        let label = format!("{} {percent}%", store.tr("composer.contextShort"));
        let tooltip = counts.map_or_else(
            || summary.clone(),
            |(used, window)| {
                let detail = store.trv(
                    "composer.contextTokens",
                    &[("used", &tokens(used)), ("window", &tokens(window))],
                );
                format!("{summary}\n{detail}")
            },
        );
        Some(
            widgets::with_tooltip(
                div()
                    .id("context")
                    .text_xs()
                    .text_color(theme::color(cx, role))
                    .child(label),
                tooltip,
            )
            .into_any_element(),
        )
    }

    fn queue(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let model = self.model.read(cx);
        let store = &model.store;
        let thread_id = self.spec.thread.clone()?;
        let thread = store.open.get(&thread_id)?;
        if thread.queue.is_empty() {
            return None;
        }
        let running = matches!(
            thread.summary.status,
            ThreadStatus::Running | ThreadStatus::AwaitingInput
        );
        let label = store.tr(if running {
            "composer.queued"
        } else {
            "composer.queueHeld"
        });
        let cancel = store.tr("composer.cancelQueued");
        let muted = theme::color(cx, "mutedForeground");
        let entries: Vec<(String, String)> = thread
            .queue
            .iter()
            .map(|message| (message.id.clone(), queued_line(&message.content)))
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(dp(2.))
                .children(entries.into_iter().map(|(id, line)| {
                    let entity = self.model.clone();
                    let thread = thread_id.clone();
                    let queue_id = id.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap(dp(8.))
                        .px(dp(8.))
                        .py(dp(2.))
                        .rounded(dp(8.))
                        .bg(theme::color(cx, "muted"))
                        .text_xs()
                        .child(div().flex_none().text_color(muted).child(label))
                        .child(div().flex_1().min_w_0().truncate().child(line))
                        .child(
                            widgets::icon_button(
                                SharedString::from(format!("unqueue:{id}")),
                                "x",
                                cancel,
                            )
                            .xsmall()
                            .on_click(move |_, _, cx| {
                                let (thread, queue_id) = (thread.clone(), queue_id.clone());
                                entity.update(cx, |model, cx| {
                                    model.act(cx, |store| store.cancel_queued(&thread, &queue_id))
                                });
                            }),
                        )
                }))
                .into_any_element(),
        )
    }

    fn warnings(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let model = self.model.read(cx);
        let store = &model.store;
        let key = self.spec.key.clone();
        let mut warnings = Vec::new();
        let warning = theme::color(cx, "warningForeground");
        let line = |id: &str, text: String| {
            div()
                .id(ElementId::Name(id.to_owned().into()))
                .flex()
                .items_center()
                .gap(dp(6.))
                .px(dp(8.))
                .py(dp(4.))
                .rounded(dp(8.))
                .bg(theme::color(cx, "warningSurface"))
                .text_xs()
                .text_color(warning)
                .child(widgets::icon("triangle-alert", 14., warning))
                .child(div().flex_1().min_w_0().child(text))
        };
        if store.unconfirmed_drafts.contains(&key) {
            let send_anyway = store.tr("composer.resendAnyway");
            let dismiss = store.tr("common.close");
            let (model_a, key_a) = (self.model.clone(), key.clone());
            let (model_b, key_b) = (self.model.clone(), key.clone());
            let entity = cx.entity();
            warnings.push(
                line(
                    "unconfirmed",
                    store.tr("composer.deliveryUnknown").to_owned(),
                )
                .child(
                    Button::new("send-anyway")
                        .outline()
                        .xsmall()
                        .label(send_anyway)
                        .disabled(self.spec.blocked.is_some() || self.sending(cx))
                        .on_click(move |_, window, cx| {
                            let key = key_a.clone();
                            model_a.update(cx, |model, cx| {
                                model.act(cx, |store| store.confirm_verbatim_resend(&key))
                            });
                            entity.update(cx, |this, cx| this.send(window, cx));
                        }),
                )
                .child(
                    widgets::icon_button("dismiss-unconfirmed", "x", dismiss)
                        .xsmall()
                        .on_click(move |_, _, cx| {
                            let key = key_b.clone();
                            model_b.update(cx, |model, cx| {
                                model.act(cx, |store| store.dismiss_unconfirmed_draft(&key))
                            });
                        }),
                )
                .into_any_element(),
            );
        }
        if let Some(notice) = store.draft_notices.get(&key) {
            let text = store.tr(match notice {
                DraftNotice::NotKept => "composer.draftNotKept",
                DraftNotice::ImagesLost => "composer.draftImagesLost",
            });
            warnings.push(line("draft-notice", text.to_owned()).into_any_element());
        }
        let draft = store.drafts.get(&key);
        if let Some(draft) = draft {
            if let Some(command) = leaving_command(&draft.text, &self.spec.commands) {
                let text = store.trv(
                    "composer.leavesThread",
                    &[("command", &format!("/{command}"))],
                );
                warnings.push(line("leaving", text).into_any_element());
            } else if let Some(command) =
                unlisted_command(&draft.text, &self.spec.commands, draft.attachments.len())
            {
                let offered = self.menu.as_ref().is_some_and(|m| {
                    !m.mention
                        && !m.rows.is_empty()
                        && !m.rows.iter().any(|r| r.key() == format!("/{command}"))
                });
                if !offered && !self.spec.commands.is_empty() {
                    let text = store.trv(
                        "composer.unlistedCommand",
                        &[("command", &format!("/{command}"))],
                    );
                    warnings.push(line("unlisted", text).into_any_element());
                }
            }
        }
        warnings
    }

    fn menu_view(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        if !menu.mention && menu.rows.is_empty() {
            return None;
        }
        let store = &self.model.read(cx).store;
        let heading = store.tr(if menu.mention {
            "composer.files"
        } else {
            "composer.commands"
        });
        let none = store.tr("composer.noFiles");
        let muted = theme::color(cx, "mutedForeground");
        let selected = menu.selected;
        let rows: Vec<AnyElement> = menu
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let (icon, label, detail) = match row {
                    MenuRow::Command(command) => (
                        "slash",
                        format!("/{}", command.name),
                        command
                            .description
                            .clone()
                            .or_else(|| command.input_hint.clone())
                            .unwrap_or_default(),
                    ),
                    MenuRow::File(path) => ("file", basename(path).to_owned(), path.clone()),
                };
                div()
                    .id(("menu-row", index))
                    .flex()
                    .items_center()
                    .gap(dp(8.))
                    .px(dp(8.))
                    .py(dp(4.))
                    .rounded(dp(6.))
                    .cursor_pointer()
                    .when(index == selected, |d| d.bg(theme::color(cx, "accent")))
                    .child(widgets::icon(icon, 14., muted))
                    .child(div().flex_none().font_family(rows::mono(cx)).child(label))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(muted)
                            .child(detail),
                    )
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if let Some(menu) = &mut this.menu
                            && menu.selected != index
                        {
                            menu.selected = index;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            this.accept(index, window, cx);
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        let empty = rows.is_empty();
        Some(
            div()
                .id("composer-menu")
                .absolute()
                .bottom(relative(1.))
                .left_0()
                .right_0()
                .mb(dp(4.))
                .max_h(dp(256.))
                .overflow_y_scroll()
                .occlude()
                .p(dp(4.))
                .rounded(dp(12.))
                .border_1()
                .border_color(theme::color(cx, "border"))
                .bg(theme::color(cx, "popover"))
                .shadow_lg()
                .text_sm()
                .child(
                    div()
                        .px(dp(8.))
                        .py(dp(2.))
                        .text_xs()
                        .text_color(muted)
                        .child(heading),
                )
                .children(rows)
                .when(empty, |d| {
                    d.child(
                        div()
                            .px(dp(8.))
                            .py(dp(4.))
                            .text_xs()
                            .text_color(muted)
                            .child(none),
                    )
                })
                .into_any_element(),
        )
    }

    fn thumbnails(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let attachments = self
            .model
            .read(cx)
            .store
            .drafts
            .get(&self.spec.key)
            .map(|d| d.attachments.clone())
            .unwrap_or_default();
        if attachments.is_empty() {
            return None;
        }
        let remove = self.model.read(cx).store.tr("composer.removeAttachment");
        let muted = theme::color(cx, "muted");
        let children: Vec<AnyElement> = attachments
            .iter()
            .map(|attachment| {
                let image = self.preview(attachment.id, &attachment.mime_type, cx);
                let uploading = attachment.reference.is_none();
                let id = attachment.id;
                let key = self.spec.key.clone();
                let model = self.model.clone();
                div()
                    .relative()
                    .size(dp(56.))
                    .rounded(dp(8.))
                    .bg(muted)
                    .when_some(image, |d, image| {
                        let (model, shown) = (self.model.clone(), image.clone());
                        d.child(
                            div()
                                .id(("expand-image", id))
                                .cursor_pointer()
                                .child(
                                    img(image)
                                        .size(dp(56.))
                                        .rounded(dp(8.))
                                        .object_fit(ObjectFit::Cover),
                                )
                                .on_click(move |_, _, cx| {
                                    lightbox::show(&model, shown.clone(), None, cx)
                                }),
                        )
                    })
                    .when(uploading, |d| {
                        d.opacity(0.6).child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Spinner::new().small()),
                        )
                    })
                    .child(
                        div().absolute().top(dp(-6.)).right(dp(-6.)).child(
                            widgets::icon_button(("remove-image", id), "x", remove)
                                .xsmall()
                                .rounded(gpui_kit::component::button::ButtonRounded::Large)
                                .bg(theme::color(cx, "popover"))
                                .on_click(move |_, _, cx| {
                                    let key = key.clone();
                                    model.update(cx, |model, cx| {
                                        model.act(cx, |store| store.remove_attachment(&key, id))
                                    });
                                }),
                        ),
                    )
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(dp(8.))
                .px(dp(12.))
                .pt(dp(10.))
                .children(children)
                .into_any_element(),
        )
    }
}

fn remember_option(
    store: &mut verre_client::Store,
    thread_id: &str,
    option: &ConfigOption,
    value: &str,
) {
    use verre_client::prefs::{OptionChange, remember_agent_option};
    let Some(summary) = store.threads.get(thread_id) else {
        return;
    };
    let agent_id = summary.agent_id.clone();
    let cwd = summary.cwd.clone().filter(|cwd| {
        !verre_client::sidebar::is_scratch_or_temp(cwd)
            && !verre_client::sidebar::is_quick_chat_folder(
                cwd,
                &store.projects,
                store.app.as_ref(),
            )
    });
    let active_model = store.open.get(thread_id).and_then(|t| {
        t.options
            .iter()
            .find(|o| o.category == ConfigCategory::Model)
            .map(|o| o.current_value.clone())
    });
    let agent_options = remember_agent_option(
        &store.prefs,
        OptionChange {
            agent_id: &agent_id,
            cwd: cwd.as_deref(),
            option,
            value,
            default_value: None,
            active_model: active_model.as_deref(),
            scope: store.ui.bypass_memory_scope,
        },
    );
    store.save_pref("agentOptions", agent_options, true);
}

fn option_menu(
    menu: PopupMenu,
    entity: &Entity<Composer>,
    id: &str,
    current: &str,
    list: &[Choice],
    _: &mut Context<PopupMenu>,
) -> PopupMenu {
    let mut menu = menu;
    if list.len() > 12 {
        menu = menu.scrollable(true).max_h(px(420.));
    }
    let mut section = "";
    for choice in list {
        if choice.section != section {
            section = &choice.section;
            menu = menu.separator().label(choice.section.clone());
        }
        let entity = entity.clone();
        let id = id.to_owned();
        let value = choice.value.clone();
        let mut item = PopupMenuItem::new(choice.label.clone()).checked(choice.value == current);
        if choice.danger {
            item = item.icon(widgets::lucide("shield-off"));
        }
        menu = menu.item(item.on_click(move |_, _, cx| {
            let (id, value) = (id.clone(), value.clone());
            entity.update(cx, |this, cx| this.set_option(id, value, cx));
        }));
    }
    menu
}

fn queued_line(content: &[ContentBlock]) -> String {
    let parts: Vec<String> = content
        .iter()
        .map(|block| match block {
            ContentBlock::Text { text } => text.split_whitespace().collect::<Vec<_>>().join(" "),
            ContentBlock::Image { .. } => "[Image]".into(),
            ContentBlock::File { path, name } => {
                format!(
                    "@{}",
                    name.clone().unwrap_or_else(|| basename(path).to_owned())
                )
            }
        })
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        "…".into()
    } else {
        parts.join(" ")
    }
}

fn mime_of(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

fn placeholder(model: &Model, spec: &Spec) -> String {
    let store = &model.store;
    if spec.read_only {
        store.tr("composer.readOnly").to_owned()
    } else {
        store.trv("composer.placeholder", &[("agent", &spec.agent_name)])
    }
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (primary, rest) = partition(&self.spec.options);
        let primary: Vec<ConfigOption> = primary.into_iter().cloned().collect();
        let rest: Vec<ConfigOption> = rest.into_iter().cloned().collect();
        let store = &self.model.read(cx).store;
        let running = self
            .spec
            .thread
            .as_ref()
            .and_then(|id| store.threads.get(id))
            .is_some_and(|t| {
                matches!(
                    t.status,
                    ThreadStatus::Running | ThreadStatus::AwaitingInput
                )
            });
        let mid_turn = store
            .agents
            .iter()
            .any(|a| a.id == self.spec.agent_id && a.capabilities.mid_turn_input);
        let send_label = self.spec.blocked.clone().unwrap_or_else(|| {
            store
                .tr(if !running {
                    "composer.send"
                } else if mid_turn {
                    "composer.steer"
                } else {
                    "composer.queue"
                })
                .to_owned()
        });
        let stop_label = store.tr("composer.stop");
        let take_back = store.tr("composer.cancelSend");
        let sending = store.is_sending(&self.spec.key);
        let cancellable = store.outgoing.get(&self.spec.key).is_some_and(|o| {
            o.stage != Stage::Delivered && store.connection == verre_client::store::Status::Open
        });
        let has_content = store
            .drafts
            .get(&self.spec.key)
            .is_some_and(|d| !d.text.trim().is_empty() || !d.attachments.is_empty());
        let can_send = self.can_send(cx);

        let mut toolbar = div().flex().items_center().gap(dp(2.)).flex_wrap();
        toolbar = toolbar.child(self.add_menu(cx));
        for option in &primary {
            toolbar = toolbar.child(self.option_button(option, cx));
        }
        if !rest.is_empty() {
            toolbar = toolbar.child(self.more_button(rest, cx));
        }
        let mut actions = div().flex().items_center().gap(dp(6.));
        actions = actions.children(self.usage_chip(cx));
        if sending && cancellable {
            actions = actions.child(
                widgets::icon_button("take-back", "square", take_back).on_click(cx.listener(
                    |this, _, _, cx| {
                        let key = this.spec.key.clone();
                        this.model.update(cx, |model, cx| {
                            model.act(cx, |store| store.cancel_send(&key))
                        });
                    },
                )),
            );
        } else if running {
            actions = actions.child(
                Button::new("stop")
                    .secondary()
                    .small()
                    .rounded(gpui_kit::component::button::ButtonRounded::Large)
                    .icon(widgets::lucide("square"))
                    .tooltip(stop_label)
                    .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
            );
        }
        if !running || has_content {
            actions = actions.child(
                Button::new("send")
                    .primary()
                    .small()
                    .rounded(gpui_kit::component::button::ButtonRounded::Large)
                    .icon(widgets::lucide("arrow-up"))
                    .loading(sending)
                    .disabled(!can_send)
                    .tooltip(send_label)
                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
            );
        }

        let entity = cx.entity();
        let paste_entity = entity.clone();
        let box_view = div()
            .flex()
            .flex_col()
            .rounded(dp(18.))
            .border_1()
            .border_color(theme::color(cx, "border"))
            .bg(theme::color(cx, "card"))
            .shadow_xs()
            .children(self.thumbnails(cx))
            .child(
                div().px(dp(6.)).pt(dp(6.)).child(
                    Textarea::new(&self.input)
                        .appearance(false)
                        .bordered(false)
                        .disabled(self.spec.read_only)
                        .on_paste(move |item, _, cx| {
                            paste_entity.update(cx, |this, cx| this.paste(item, cx))
                        }),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .gap(dp(8.))
                    .px(dp(8.))
                    .pb(dp(8.))
                    .child(toolbar.flex_1())
                    .child(actions),
            );

        let drop_border = theme::color(cx, "ring");
        div()
            .key_context("Composer")
            .relative()
            .flex()
            .flex_col()
            .gap(dp(6.))
            .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                if this.menu.as_ref().is_some_and(|m| !m.rows.is_empty()) {
                    let selected = this.menu.as_ref().map_or(0, |m| m.selected);
                    this.accept(selected, window, cx);
                    cx.stop_propagation();
                    return;
                }
                let modifiers = window.modifiers();
                let platform = action.secondary;
                let other = modifiers.alt;
                let draft = this.input.read(cx).value().to_string();
                let pref = this.model.read(cx).store.ui.send_key;
                if enter_sends(pref, platform, other, action.shift, &draft) {
                    this.send(window, cx);
                    cx.stop_propagation();
                } else if action.secondary {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                if this.move_selection(-1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                if this.move_selection(1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                if this.menu.as_ref().is_some_and(|m| !m.rows.is_empty()) {
                    let selected = this.menu.as_ref().map_or(0, |m| m.selected);
                    this.accept(selected, window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if this.menu.take().is_some() {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.add_paths(paths.paths().to_vec(), cx)
            }))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.border_color(drop_border))
            .children(self.queue(cx))
            .children(self.warnings(cx))
            .child(box_view)
            .children(self.menu_view(cx))
    }
}

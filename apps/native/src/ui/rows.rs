//! Building blocks of timeline rows.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use base64::Engine as _;
use gpui_kit::component::{Sizable as _, clipboard::Clipboard};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    drafts::Attachment,
    prefs::ChatWidth,
    store::{AttachmentSource, Outgoing, Store},
};
use verre_proto::ContentBlock;

use super::widgets::dp;
use super::{lightbox, widgets};
use crate::{model::Model, theme};

/// The widest the chat column gets, in design pixels; `None` for the whole width. By itself it
/// grows with the page as far as lines stay easy to read, the same on the web.
pub fn column_width(model: &Model) -> Option<f32> {
    match model.store.ui.chat_width {
        ChatWidth::Standard => Some((model.page_width * 0.6).clamp(46. * 16., 60. * 16.)),
        ChatWidth::Wide => Some(60. * 16.),
        ChatWidth::Full => None,
    }
}

/// The centred chat column, as wide as the width preference says, for the boxes under the
/// conversation and on the new thread page.
pub fn column(model: &Model, content: AnyElement) -> Div {
    div()
        .w_full()
        .flex()
        .justify_center()
        .px(dp(20.))
        .child(chat(model, content))
}

/// A row of the conversation. As on the web its margins are inside the column, so text sits
/// 20px in from the edges of the box below.
pub fn message_column(model: &Model, content: AnyElement) -> Div {
    div()
        .w_full()
        .flex()
        .justify_center()
        .child(chat(model, content).px(dp(20.)))
}

fn chat(model: &Model, content: AnyElement) -> Div {
    div()
        .w_full()
        // Otherwise layout asks for the narrowest width the content could take on every frame,
        // which wraps a long draft once at no width at all.
        .min_w_0()
        .when_some(column_width(model), |d, width| d.max_w(rems(width / 16.)))
        .text_size(rems(model.store.ui.chat_font_size as f32 / 16.))
        .line_height(relative(1.6))
        .font_family(theme::chat_font(model))
        .child(content)
}

pub fn icon_box(icon: impl IntoElement) -> Div {
    div()
        .size(dp(24.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(icon)
}

/// Names a work row. One that expands is a button with that state, the rest read as text.
pub fn log_name(
    header: Stateful<Div>,
    name: String,
    open: Option<bool>,
    toggle: impl Fn(&mut App) + 'static,
) -> Stateful<Div> {
    match open {
        Some(open) => super::widgets::disclosure(header, open, toggle),
        None => header
            .role(Role::Label)
            .aria_value(SharedString::from(name.clone())),
    }
    .aria_label(name)
}

/// The one-line header of a work row; `open` is `None` for rows that cannot expand.
pub fn log_header(
    id: impl Into<ElementId>,
    icon: impl IntoElement,
    label: impl IntoElement,
    open: Option<bool>,
    cx: &App,
) -> Stateful<Div> {
    let muted = theme::color(cx, "mutedForeground");
    let foreground = theme::color(cx, "foreground");
    let ring = theme::color(cx, "ring");
    div()
        .id(id)
        .min_h(dp(24.))
        .flex()
        .items_center()
        .gap(dp(8.))
        .rounded(dp(6.))
        .text_sm()
        .text_color(muted)
        .when(open.is_some(), |d| {
            // A focusable row is a button: Enter and Space click it.
            d.tab_index(0)
                .border_1()
                .my(px(-1.))
                .border_color(transparent_black())
                .focus_visible(move |s| s.border_color(ring.opacity(0.7)))
                .cursor_pointer()
                .hover(|s| s.text_color(foreground))
        })
        .child(icon_box(icon))
        .child(div().flex_1().min_w_0().overflow_hidden().child(label))
}

/// Goes after a work row's trailing text, as on the web; rows that cannot expand have none.
pub fn log_chevron(open: Option<bool>, cx: &App) -> Option<Div> {
    let faint = theme::color(cx, "mutedForeground").opacity(0.6);
    open.map(|open| {
        let name = if open {
            "chevron-down"
        } else {
            "chevron-right"
        };
        icon_box(widgets::icon(name, 12., faint)).size(dp(16.))
    })
}

pub fn diff_counts(added: u64, removed: u64, cx: &App) -> Div {
    counts(Some(added), Some(removed), cx)
}

/// The counts beside a listed file, which leave out a side without any lines.
pub fn file_counts(added: Option<u64>, removed: Option<u64>, cx: &App) -> Div {
    let some = |count: Option<u64>| count.filter(|count| *count > 0);
    counts(some(added), some(removed), cx)
}

fn counts(added: Option<u64>, removed: Option<u64>, cx: &App) -> Div {
    div()
        .flex_none()
        .flex()
        .gap(dp(4.))
        .text_xs()
        .font_family(mono(cx))
        .children(added.map(|count| {
            div()
                .text_color(theme::color(cx, "diffAdditionForeground"))
                .child(format!("+{count}"))
        }))
        .children(removed.map(|count| {
            div()
                .text_color(theme::color(cx, "diffDeletionForeground"))
                .child(format!("−{count}"))
        }))
}

pub fn mono(cx: &App) -> SharedString {
    gpui_kit::component::ActiveTheme::theme(cx)
        .mono_font_family
        .clone()
}

fn image_format(mime: &str) -> Option<ImageFormat> {
    Some(match mime {
        "image/png" => ImageFormat::Png,
        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::Webp,
        "image/bmp" => ImageFormat::Bmp,
        "image/svg+xml" => ImageFormat::Svg,
        "image/tiff" => ImageFormat::Tiff,
        _ => return None,
    })
}

/// A decoded image from inline base64 or a `data:` URI.
pub fn decode_image(mime: &str, data: &str) -> Option<Arc<Image>> {
    let (mime, data) = match data.strip_prefix("data:") {
        Some(rest) => {
            let (head, body) = rest.split_once(',')?;
            (head.split(';').next()?.to_owned(), body)
        }
        None => (mime.to_owned(), data),
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .ok()?;
    Some(Arc::new(Image::from_bytes(image_format(&mime)?, bytes)))
}

/// A picture that opens over the window when clicked.
fn expandable(
    id: String,
    image: Arc<Image>,
    thumbnail: impl IntoElement,
    model: &Entity<Model>,
) -> AnyElement {
    let model = model.clone();
    div()
        .id(ElementId::Name(id.into()))
        .cursor_pointer()
        .child(thumbnail)
        .on_click(move |_, _, cx| lightbox::show(&model, image.clone(), None, cx))
        .into_any_element()
}

pub fn inline_image(key: &str, mime: &str, data: &str, model: &Entity<Model>) -> AnyElement {
    match decode_image(mime, data) {
        Some(image) => div()
            .flex()
            .child(expandable(
                format!("image:{key}"),
                image.clone(),
                img(image)
                    .max_h(dp(320.))
                    .max_w_full()
                    .object_fit(ObjectFit::Contain)
                    .rounded(dp(8.)),
                model,
            ))
            .into_any_element(),
        None => div().into_any_element(),
    }
}

/// An image the message only links to: nothing is fetched for it, its address opens instead.
fn linked_image(id: String, url: String, cx: &App) -> AnyElement {
    let open = url.clone();
    div()
        .id(ElementId::Name(id.into()))
        .max_w(dp(320.))
        .flex()
        .items_center()
        .gap(dp(4.))
        .rounded(dp(8.))
        .border_1()
        .border_color(theme::color(cx, "border"))
        .px(dp(8.))
        .py(dp(4.))
        .text_xs()
        .cursor_pointer()
        .child(widgets::icon(
            "image",
            12.,
            theme::color(cx, "mutedForeground"),
        ))
        .child(div().min_w_0().truncate().child(url))
        .on_click(move |_, _, cx| cx.open_url(&open))
        .into_any_element()
}

/// A picture of a message, no larger than its box: a tall one is laid out by its own height, so
/// what reaches past the box is cut off instead of covering the text below.
fn thumbnail(image: Arc<Image>) -> Div {
    div()
        .max_w(dp(160.))
        .max_h(dp(224.))
        .flex()
        .items_center()
        .overflow_hidden()
        .rounded(dp(10.))
        .child(
            img(image)
                .max_w(dp(160.))
                .rounded(dp(10.))
                .object_fit(ObjectFit::Cover),
        )
}

/// The images of a user message, decoded from inline data or linked by URL.
pub fn images(content: &[ContentBlock], key: &str, model: &Entity<Model>, cx: &App) -> Option<Div> {
    let images: Vec<AnyElement> = content
        .iter()
        .enumerate()
        .filter_map(|(index, block)| {
            let ContentBlock::Image {
                mime_type,
                data,
                uri,
            } = block
            else {
                return None;
            };
            let id = format!("{key}:{index}");
            let image = match data.as_deref().filter(|d| !d.is_empty()) {
                Some(data) => decode_image(mime_type, data)?,
                None => {
                    let uri = uri.as_deref()?;
                    if uri.starts_with("data:") {
                        decode_image(mime_type, uri)?
                    } else if uri.starts_with("http://") || uri.starts_with("https://") {
                        return Some(linked_image(id, uri.to_owned(), cx));
                    } else {
                        return None;
                    }
                }
            };
            Some(expandable(id, image.clone(), thumbnail(image), model))
        })
        .collect();
    (!images.is_empty()).then(|| div().flex().flex_wrap().gap(dp(8.)).children(images))
}

pub fn file_chip(path: &str, cx: &App) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(dp(4.))
        .text_xs()
        .opacity(0.8)
        .child(widgets::icon(
            "file",
            12.,
            theme::color(cx, "messageForeground"),
        ))
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(mono(cx))
                .child(path.to_owned()),
        )
        .into_any_element()
}

pub fn copy_button(id: SharedString, value: String) -> impl IntoElement {
    Clipboard::new(id).value(value)
}

pub fn clock(ts: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ts)
        .map(|date| {
            date.with_timezone(&chrono::Local)
                .format("%H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

/// The blinking block shown before the first streamed text.
pub fn cursor(cx: &App) -> impl IntoElement {
    div()
        .w(dp(8.))
        .h(dp(16.))
        .rounded(dp(2.))
        .bg(theme::color(cx, "mutedForeground").opacity(0.6))
}

/// Pictures of a message on its way, decoded once from what was attached.
pub fn sent_pictures(store: &Store, attachments: &[Attachment]) -> Vec<Arc<Image>> {
    thread_local! {
        static SENT: RefCell<HashMap<u64, Arc<Image>>> = RefCell::default();
    }
    attachments
        .iter()
        .filter_map(|attachment| {
            if let Some(image) = SENT.with_borrow(|sent| sent.get(&attachment.id).cloned()) {
                return Some(image);
            }
            let bytes = match store.attachment_source(attachment.id)? {
                AttachmentSource::Bytes(bytes) => bytes.to_vec(),
                AttachmentSource::Path(path) => std::fs::read(path).ok()?,
            };
            let image = Arc::new(Image::from_bytes(
                image_format(&attachment.mime_type)?,
                bytes,
            ));
            SENT.with_borrow_mut(|sent| {
                if sent.len() >= 16 {
                    sent.clear();
                }
                sent.insert(attachment.id, image.clone());
            });
            Some(image)
        })
        .collect()
}

/// A sent message that the thread does not show yet.
pub fn outgoing(
    outgoing: &Outgoing,
    pictures: Vec<Arc<Image>>,
    status: String,
    hint: Option<String>,
    cancel: Option<impl IntoElement>,
    cx: &App,
) -> AnyElement {
    let muted = theme::color(cx, "mutedForeground");
    div()
        .pt(dp(24.))
        .flex()
        .flex_col()
        .items_end()
        .gap(dp(4.))
        .when(!pictures.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(dp(8.))
                    .children(pictures.into_iter().map(thumbnail)),
            )
        })
        .when(!outgoing.draft.text.is_empty(), |d| {
            d.child(
                div()
                    .max_w(relative(0.8))
                    .rounded(dp(16.))
                    .px(dp(14.))
                    .py(dp(10.))
                    .bg(theme::color(cx, "messageSurface"))
                    .opacity(0.8)
                    .child(outgoing.draft.text.clone()),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(dp(6.))
                .text_xs()
                .text_color(muted)
                .child(widgets::spinner().small().color(muted))
                .child(super::motion::shine(
                    "outgoing".into(),
                    status,
                    muted,
                    theme::color(cx, "foreground"),
                ))
                .children(cancel),
        )
        .when_some(hint, |d, hint| {
            d.child(div().text_xs().text_color(muted).child(hint))
        })
        .into_any_element()
}

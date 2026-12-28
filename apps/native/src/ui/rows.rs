//! Building blocks of timeline rows.

use std::sync::Arc;

use base64::Engine as _;
use gpui_kit::component::{Sizable as _, clipboard::Clipboard, spinner::Spinner};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;
use verre_client::{
    prefs::ChatWidth,
    store::Outgoing,
    timeline::{DiffLine, LineKind},
};
use verre_proto::ContentBlock;

use super::widgets::dp;
use super::{lightbox, widgets};
use crate::{model::Model, theme};

/// The widest the chat column gets, in design pixels; `None` for the whole width.
pub fn column_width(model: &Model) -> Option<f32> {
    match model.store.ui.chat_width {
        ChatWidth::Standard => Some(46. * 16.),
        ChatWidth::Wide => Some(60. * 16.),
        ChatWidth::Full => None,
    }
}

/// The centred chat column, as wide as the width preference says.
pub fn column(model: &Model, content: AnyElement) -> Div {
    let inner = div()
        .w_full()
        .when_some(column_width(model), |d, width| d.max_w(rems(width / 16.)))
        .text_size(rems(model.store.ui.chat_font_size as f32 / 16.))
        .line_height(relative(1.6))
        .font_family(theme::chat_font(model))
        .child(content);
    div()
        .w_full()
        .flex()
        .justify_center()
        .px(dp(20.))
        .child(inner)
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
            d.cursor_pointer().hover(|s| s.text_color(foreground))
        })
        .child(icon_box(icon))
        .child(div().flex_1().min_w_0().overflow_hidden().child(label))
        .when_some(open, |d, open| {
            d.child(widgets::icon(
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                14.,
                muted,
            ))
        })
}

pub fn diff_counts(added: u64, removed: u64, cx: &App) -> Div {
    div()
        .flex_none()
        .flex()
        .gap(dp(4.))
        .text_xs()
        .font_family(mono(cx))
        .child(
            div()
                .text_color(theme::color(cx, "diffAdditionForeground"))
                .child(format!("+{added}")),
        )
        .child(
            div()
                .text_color(theme::color(cx, "diffDeletionForeground"))
                .child(format!("−{removed}")),
        )
}

pub fn mono(cx: &App) -> SharedString {
    gpui_kit::component::ActiveTheme::theme(cx)
        .mono_font_family
        .clone()
}

/// A bordered monospaced box with its own scroll.
fn code_box(key: &str, header: Option<AnyElement>, body: Div, cx: &App) -> Div {
    div()
        .rounded(dp(10.))
        .border_1()
        .border_color(theme::color(cx, "border"))
        .bg(theme::color(cx, "codeBackground"))
        .overflow_hidden()
        .children(header.map(|header| {
            div()
                .px(dp(12.))
                .py(dp(4.))
                .border_b_1()
                .border_color(theme::color(cx, "border"))
                .child(header)
        }))
        .child(
            div()
                .id(ElementId::Name(format!("code:{key}").into()))
                .max_h(dp(384.))
                .overflow_y_scroll()
                .overflow_x_scroll()
                .child(body),
        )
}

/// Lines shown at once in a diff or terminal box; the rest is reached by copying.
const SHOWN_LINES: usize = 1000;

pub fn diff_block(key: &str, path: &str, lines: &[DiffLine], cx: &App) -> AnyElement {
    let add = theme::color(cx, "diffAddition");
    let del = theme::color(cx, "diffDeletion");
    let add_text = theme::color(cx, "diffAdditionForeground");
    let del_text = theme::color(cx, "diffDeletionForeground");
    let muted = theme::color(cx, "mutedForeground");
    let whole = lines
        .iter()
        .map(|line| {
            let mark = match line.kind {
                LineKind::Add => "+",
                LineKind::Del => "-",
                LineKind::Context => " ",
                LineKind::Hunk => "",
            };
            format!("{mark}{}", line.text)
        })
        .collect::<Vec<_>>()
        .join("\n");
    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(dp(8.))
        .text_xs()
        .text_color(muted)
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(mono(cx))
                .child(path.to_owned()),
        )
        .child(Clipboard::new(SharedString::from(format!("copy-diff:{key}"))).value(whole))
        .into_any_element();
    let body = div()
        .flex()
        .flex_col()
        .py(dp(4.))
        .font_family(mono(cx))
        .text_size(rems(12. / 16.))
        .line_height(dp(18.))
        .children(lines.iter().take(SHOWN_LINES).map(|line| {
            let (mark, bg, color) = match line.kind {
                LineKind::Add => ("+", Some(add), Some(add_text)),
                LineKind::Del => ("−", Some(del), Some(del_text)),
                LineKind::Context => (" ", None, None),
                LineKind::Hunk => ("", None, Some(muted)),
            };
            div()
                .flex()
                .px(dp(12.))
                .whitespace_nowrap()
                .when_some(bg, |d, bg| d.bg(bg))
                .when_some(color, |d, color| d.text_color(color))
                .child(div().w(dp(14.)).flex_none().child(mark))
                .child(line.text.clone())
        }));
    code_box(key, Some(header), body, cx).into_any_element()
}

pub fn terminal_block(key: &str, command: Option<&str>, output: &str, cx: &App) -> AnyElement {
    let muted = theme::color(cx, "mutedForeground");
    let shown: String = output
        .lines()
        .take(SHOWN_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    let header = command.map(|command| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(dp(8.))
            .text_xs()
            .font_family(mono(cx))
            .child(div().min_w_0().truncate().text_color(muted).child(format!(
                "$ {}",
                verre_client::timeline::unwrap_shell(command)
            )))
            .child(
                Clipboard::new(SharedString::from(format!("copy-terminal:{key}")))
                    .value(output.to_owned()),
            )
            .into_any_element()
    });
    let body = div()
        .px(dp(12.))
        .py(dp(8.))
        .font_family(mono(cx))
        .text_size(rems(12. / 16.))
        .line_height(dp(18.))
        .child(gpui_kit::base::SelectableText::new(
            ElementId::Name(format!("output:{key}").into()),
            shown,
        ));
    code_box(key, header, body, cx).into_any_element()
}

/// Plain output of a tool, as written.
pub fn text_block(key: &str, text: &str, cx: &App) -> AnyElement {
    let shown: String = text
        .lines()
        .take(SHOWN_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    div()
        .id(ElementId::Name(format!("text:{key}").into()))
        .max_h(dp(256.))
        .overflow_y_scroll()
        .font_family(mono(cx))
        .text_size(rems(12. / 16.))
        .line_height(dp(18.))
        .child(gpui_kit::base::SelectableText::new(
            ElementId::Name(format!("text-body:{key}").into()),
            shown,
        ))
        .into_any_element()
}

pub fn json_block(key: &str, label: &str, value: &Value, cx: &App) -> AnyElement {
    let text = serde_json::to_string_pretty(value).unwrap_or_default();
    let shown: String = text
        .lines()
        .take(SHOWN_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    let header = div()
        .flex()
        .justify_between()
        .text_xs()
        .text_color(theme::color(cx, "mutedForeground"))
        .child(label.to_owned())
        .child(Clipboard::new(SharedString::from(format!("copy-json:{key}"))).value(text))
        .into_any_element();
    let body = div()
        .px(dp(12.))
        .py(dp(8.))
        .font_family(mono(cx))
        .text_size(rems(12. / 16.))
        .line_height(dp(18.))
        .child(gpui_kit::base::SelectableText::new(
            ElementId::Name(format!("json:{key}").into()),
            shown,
        ));
    code_box(key, Some(header), body, cx).into_any_element()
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
fn expandable(id: String, image: Arc<Image>, thumbnail: Img, model: &Entity<Model>) -> AnyElement {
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
                img(image).max_h(dp(256.)).max_w_full().rounded(dp(8.)),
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
            let thumbnail = img(image.clone())
                .max_w(dp(160.))
                .max_h(dp(224.))
                .rounded(dp(10.))
                .object_fit(ObjectFit::Cover);
            Some(expandable(id, image, thumbnail, model))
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

/// A sent message that the thread does not show yet.
pub fn outgoing(
    outgoing: &Outgoing,
    status: String,
    hint: Option<&'static str>,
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
        .child(
            div()
                .max_w(relative(0.8))
                .rounded(dp(16.))
                .px(dp(14.))
                .py(dp(10.))
                .bg(theme::color(cx, "messageSurface"))
                .opacity(0.8)
                .when(!outgoing.draft.text.is_empty(), |d| {
                    d.child(outgoing.draft.text.clone())
                })
                .when(!outgoing.draft.attachments.is_empty(), |d| {
                    d.child(
                        div().flex().gap(dp(4.)).children(
                            outgoing
                                .draft
                                .attachments
                                .iter()
                                .map(|_| widgets::icon("image-plus", 16., muted)),
                        ),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(dp(6.))
                .text_xs()
                .text_color(muted)
                .child(Spinner::new().xsmall().color(muted))
                .child(status)
                .children(cancel),
        )
        .when_some(hint, |d, hint| {
            d.child(div().text_xs().text_color(muted).child(hint))
        })
        .into_any_element()
}

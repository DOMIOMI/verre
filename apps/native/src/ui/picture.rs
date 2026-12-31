//! Pictures in Markdown (`Picture` in `apps/web/src/components/chat/Markdown.tsx`): those on this
//! machine are read through the core and drawn, those on the web are only named, since asking for
//! one could tell its server what was in the conversation.

use std::{collections::HashMap, sync::Arc};

use gpui_kit::component::{
    text::{
        InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
        markdown_ast as mdast,
    },
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    markdown::{FileTarget, LinkTarget, Picture, is_network_path},
    outline,
};
use verre_proto::rpc::{FilePreviewContent, WorkspaceFileResult};

use super::{
    lightbox,
    markdown::Links,
    rows,
    widgets::{self, dp},
};
use crate::theme;

/// Pictures kept; past this they are read again.
const KEPT: usize = 64;
/// The most height a picture takes in a reply, alone and in a line of text.
const HEIGHT: f32 = 320.;
const IN_LINE: Size<f32> = Size {
    width: 240.,
    height: 160.,
};

#[derive(Clone)]
enum State {
    Loading,
    Ready(Arc<Image>),
    /// Holds whether the text was still being written, when the file may not have been there yet.
    Failed(bool),
}

/// The view drawing it, the folder, the thread and the path.
type Key = (EntityId, String, Option<String>, String);

#[derive(Default)]
struct Pictures(HashMap<Key, State>);

impl Global for Pictures {}

/// Drops the pictures of documents, when one is read again.
pub fn forget(cx: &mut App) {
    drop_where(
        |key, state| key.2.is_none() && !matches!(state, State::Loading),
        cx,
    );
}

fn drop_where(gone: impl Fn(&Key, &State) -> bool, cx: &mut App) {
    let mut dropped = Vec::new();
    cx.default_global::<Pictures>().0.retain(|key, state| {
        let gone = gone(key, state);
        if let (true, State::Ready(image)) = (gone, &*state) {
            dropped.push(image.clone());
        }
        !gone
    });
    for image in dropped {
        image.remove_asset(cx);
    }
}

fn load(links: &Links, key: Key, streaming: bool, cx: &mut App) {
    if cx.default_global::<Pictures>().0.len() >= KEPT {
        drop_where(|_, state| !matches!(state, State::Loading), cx);
    }
    cx.default_global::<Pictures>()
        .0
        .insert(key.clone(), State::Loading);
    let model = links.model.clone();
    cx.defer(move |cx| {
        let (_, cwd, thread, path) = &key;
        let params = serde_json::json!({"cwd": cwd, "path": path, "threadId": thread});
        let receiver = model.update(cx, |model, cx| {
            model.ask::<WorkspaceFileResult>(cx, "workspace.readFile", params)
        });
        cx.spawn(async move |cx| {
            let content = match receiver.await {
                Ok(Ok(result)) => Some(result.content),
                _ => None,
            };
            let image = match content {
                Some(FilePreviewContent::Image { mime_type, base64 }) => {
                    rows::decode_image(&mime_type, &base64)
                }
                Some(FilePreviewContent::Text {
                    text,
                    truncated: false,
                    ..
                }) if key.3.to_ascii_lowercase().ends_with(".svg") => Some(Arc::new(
                    Image::from_bytes(ImageFormat::Svg, text.into_bytes()),
                )),
                _ => None,
            };
            cx.update(|cx| {
                let state = image.map_or(State::Failed(streaming), State::Ready);
                cx.default_global::<Pictures>().0.insert(key, state);
                cx.refresh_windows();
            });
        })
        .detach();
    });
}

/// One picture as written.
#[derive(Clone, PartialEq)]
pub struct Named {
    pub url: String,
    pub alt: String,
}

impl Named {
    pub fn of(node: &mdast::Node) -> Option<Self> {
        let mdast::Node::Image(image) = node else {
            return None;
        };
        Some(Self {
            url: image.url.clone(),
            alt: image.alt.clone(),
        })
    }
}

/// Where a picture is drawn.
pub struct Place<'a> {
    pub view: EntityId,
    pub links: &'a Links,
    pub streaming: bool,
    /// Tells it from the others of its view.
    pub at: usize,
    /// In a line of text, rather than on its own.
    pub in_line: bool,
}

pub fn picture(place: &Place, named: &Named, window: &mut Window, cx: &mut App) -> AnyElement {
    let links = place.links;
    let source = match &links.document {
        Some(document) => match outline::picture_path(document, &named.url) {
            Some(path) => Picture::File(FileTarget { path, line: None }),
            None => Picture::of(&named.url, false),
        },
        None => Picture::of(&named.url, links.cwd.is_some()),
    };
    let file = match source {
        Picture::File(file) => file,
        Picture::Data => {
            return match rows::decode_image("", &named.url) {
                Some(image) => drawn(place, named, image, None, window, cx),
                None => chip(place, named, None, cx),
            };
        }
        Picture::Web(host) => return chip(place, named, Some((LinkTarget::Web, host)), cx),
        Picture::Unknown => return chip(place, named, None, cx),
    };
    // Text from elsewhere, such as release notes, reads nothing here. Windows would sign in to
    // another server as soon as the path is looked at.
    let beside = links.document.is_some();
    let shared = is_network_path(&file.path);
    if (links.thread.is_none() || shared) && !beside {
        let target = (!shared || links.thread.is_some()).then_some(file);
        return chip(place, named, target.map(named_file), cx);
    }
    let (cwd, path) = links.place(&file, cx);
    let key = (place.view, cwd, links.thread.clone(), path);
    let state = cx.default_global::<Pictures>().0.get(&key).cloned();
    match state {
        Some(State::Ready(image)) => drawn(place, named, image, Some(file), window, cx),
        Some(State::Failed(streaming)) if !streaming || place.streaming => {
            chip(place, named, Some(named_file(file)), cx)
        }
        Some(State::Loading) => chip(place, named, Some(named_file(file)), cx),
        _ => {
            load(links, key, place.streaming, cx);
            chip(place, named, Some(named_file(file)), cx)
        }
    }
}

fn named_file(file: FileTarget) -> (LinkTarget, String) {
    let name = file.path.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = name.to_owned();
    (LinkTarget::File(file), name)
}

fn element_id(part: &str, place: &Place) -> ElementId {
    ElementId::Name(format!("{part}:{}:{}", place.view.as_u64(), place.at).into())
}

/// The picture, scaled down to fit; it opens over the window.
fn drawn(
    place: &Place,
    named: &Named,
    image: Arc<Image>,
    file: Option<FileTarget>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let Some((width, height)) = lightbox::natural(&image, window, cx) else {
        return chip(place, named, file.map(named_file), cx);
    };
    // Icons keep a size that can be hit; a document shows its pictures whole.
    let scale = if place.in_line {
        (IN_LINE.width / width).min(IN_LINE.height / height).min(1.)
    } else if place.links.document.is_some() {
        1.
    } else {
        (HEIGHT / height).min(1.)
    };
    let (width, height) = (width * scale, height * scale);
    let mut frame = div();
    if place.in_line {
        frame = frame.w(dp(width)).h(dp(height));
    } else {
        frame = frame.w_full().max_w(dp(width));
        frame.style().aspect_ratio = Some(width / height);
    }
    let name = file
        .as_ref()
        .map(|file| named_file(file.clone()).1)
        .filter(|name| !name.is_empty());
    let label = match named.alt.trim() {
        "" => name.clone().unwrap_or_default(),
        alt => alt.to_owned(),
    };
    let model = place.links.model.clone();
    let shown = image.clone();
    let expand = model.read(cx).store.tr("image.expand");
    let frame = frame
        .id(element_id("picture", place))
        .role(Role::Button)
        .aria_label(SharedString::from(format!("{label} · {expand}")))
        .tab_index(0)
        .cursor_pointer()
        .rounded(dp(8.))
        .overflow_hidden()
        .child(img(image).size_full().rounded(dp(8.)))
        .on_click(move |_, _, cx| lightbox::show(&model, shown.clone(), name.clone(), cx))
        .when_some(file, |d, file| {
            let (links, url) = (place.links.clone(), named.url.clone());
            d.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                let target = LinkTarget::File(file.clone());
                links.menu(event.position, target, url.clone(), cx);
            })
        });
    match label.is_empty() {
        true => frame.into_any_element(),
        false => widgets::with_tooltip(frame, label).into_any_element(),
    }
}

/// The name of a picture that is not drawn, opening it where it is; `target` also says where.
fn chip(
    place: &Place,
    named: &Named,
    target: Option<(LinkTarget, String)>,
    cx: &mut App,
) -> AnyElement {
    let muted = theme::color(cx, "mutedForeground");
    let (target, whence) = target.unzip();
    let whence = whence.filter(|whence| !whence.is_empty());
    let web = matches!(target, Some(LinkTarget::Web));
    let label = match (named.alt.trim(), whence) {
        ("", Some(whence)) => whence,
        ("", None) => named.url.clone(),
        (alt, Some(whence)) if web => format!("{alt} · {whence}"),
        (alt, _) => alt.to_owned(),
    };
    let about = match (&target, web) {
        (_, true) => {
            let store = &place.links.model.read(cx).store;
            format!("{}\n{}", store.tr("image.web"), named.url)
        }
        (Some(LinkTarget::File(file)), _) => file.label(),
        _ => named.url.clone(),
    };
    let opens = target.is_some();
    let chip = div()
        .id(element_id("picture-name", place))
        .max_w(dp(IN_LINE.width))
        .flex()
        .items_center()
        .gap(dp(4.))
        .rounded(dp(6.))
        .border_1()
        .border_color(theme::color(cx, "border"))
        .px(dp(6.))
        .text_xs()
        .line_height(dp(18.))
        .text_color(muted)
        .child(widgets::icon("image", 12., muted))
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(SharedString::from(label.clone())),
        )
        .when(opens, |d| {
            let foreground = theme::color(cx, "foreground");
            d.role(Role::Link)
                .aria_label(SharedString::from(label))
                .tab_index(0)
                .cursor_pointer()
                .hover(|s| s.text_color(foreground))
        })
        .when_some(target, |d, target| {
            let (links, url, to) = (place.links.clone(), named.url.clone(), target.clone());
            d.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                links.menu(event.position, to.clone(), url.clone(), cx);
            })
            .map(|d| {
                let (links, url) = (place.links.clone(), named.url.clone());
                d.on_click(move |event, _, cx| match &target {
                    LinkTarget::File(file) => {
                        let held = event.modifiers();
                        links.open_file(file, held.control || held.platform, cx)
                    }
                    _ => cx.open_url(&url),
                })
            })
        })
        .tooltip(move |window, cx| Tooltip::new(about.clone()).build(window, cx));
    // As wide as its name.
    div().flex().child(chip).into_any_element()
}

/// Pictures among words; those on lines of their own are blocks.
pub struct InLine {
    pub view: EntityId,
    pub links: Links,
    pub streaming: bool,
}

impl MarkdownPlugin for InLine {
    fn name(&self) -> &str {
        "verre-picture"
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let named = Named::of(node)?;
        let written = cx.node_source(node).unwrap_or_default().to_owned();
        Some(
            MarkdownNode::new("verre-picture", named.clone())
                .text(named.alt)
                .markdown(written),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        _: &InlineRenderContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let named = node.data::<Named>()?;
        let place = Place {
            view: self.view,
            links: &self.links,
            streaming: self.streaming,
            at: node.source_range().map_or(0, |range| range.start),
            in_line: true,
        };
        Some(InlineElement::new(picture(&place, named, window, cx)))
    }
}

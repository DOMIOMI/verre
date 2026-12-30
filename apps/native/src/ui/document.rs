//! A file shown as a document (`MarkdownDocument` in `apps/web/src/components/chat/Markdown.tsx`):
//! the pictures beside it, read once through the core.

use std::{collections::HashMap, sync::Arc};

use gpui_kit::*;
use verre_client::outline;
use verre_proto::rpc::{FilePreviewContent, WorkspaceFileResult};

use super::{markdown::Links, rows};

/// Pictures kept; past this they are read again.
const KEPT: usize = 64;

#[derive(Clone)]
enum Picture {
    Loading,
    Ready(Arc<Image>),
    Failed,
}

#[derive(Default)]
struct Pictures(HashMap<(String, String), Picture>);

impl Global for Pictures {}

/// Reads the pictures again, when the document is.
pub fn forget_pictures(cx: &mut App) {
    cx.default_global::<Pictures>()
        .0
        .retain(|_, picture| matches!(picture, Picture::Loading));
}

/// The picture at `url` in the document of `links`; without a document nothing is ever read.
pub fn picture(links: &Links, url: &str) -> ImageSource {
    let path = links
        .document
        .as_ref()
        .and_then(|document| outline::picture_path(document, url));
    let Some(path) = path else {
        return ImageSource::Resource(Resource::Embedded(SharedString::default()));
    };
    let key = (links.cwd.clone().unwrap_or_default(), path);
    let links = links.clone();
    ImageSource::from(move |window: &mut Window, cx: &mut App| {
        match cx.default_global::<Pictures>().0.get(&key).cloned() {
            Some(Picture::Ready(image)) => image.use_render_image(window, cx).map(Ok),
            Some(Picture::Failed) => Some(Err(ImageCacheError::Asset("not a picture".into()))),
            Some(Picture::Loading) => None,
            None => {
                load(&links, key.clone(), cx);
                None
            }
        }
    })
}

fn load(links: &Links, key: (String, String), cx: &mut App) {
    let pictures = &mut cx.default_global::<Pictures>().0;
    if pictures.len() >= KEPT {
        pictures.retain(|_, picture| matches!(picture, Picture::Loading));
    }
    pictures.insert(key.clone(), Picture::Loading);
    let model = links.model.clone();
    cx.defer(move |cx| {
        let params = serde_json::json!({"cwd": key.0, "path": key.1});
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
                }) if key.1.to_ascii_lowercase().ends_with(".svg") => Some(Arc::new(
                    Image::from_bytes(ImageFormat::Svg, text.into_bytes()),
                )),
                _ => None,
            };
            cx.update(|cx| {
                cx.default_global::<Pictures>()
                    .0
                    .insert(key, image.map_or(Picture::Failed, Picture::Ready));
                cx.refresh_windows();
            });
        })
        .detach();
    });
}

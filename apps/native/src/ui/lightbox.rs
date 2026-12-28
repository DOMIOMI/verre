//! A picture over the whole window, as `ImageLightbox.tsx`: fitted or at its own size, with
//! copying and saving.

use std::{sync::Arc, time::Duration};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::format::image_file_name;

use super::widgets::{self, dp};
use crate::model::{Model, ModelEvent};

#[derive(Clone)]
pub struct Picture {
    pub image: Arc<Image>,
    /// The name it is saved under, where it came from a file.
    pub filename: Option<String>,
}

/// Asks the window to show a picture over everything.
pub fn show(model: &Entity<Model>, image: Arc<Image>, filename: Option<String>, cx: &mut App) {
    model.update(cx, |_, cx| {
        cx.emit(ModelEvent::Lightbox(Picture { image, filename }))
    });
}

/// An SVG drawn into a PNG, for the clipboard.
fn as_png(image: &Image, cx: &App) -> Result<Image, String> {
    let drawn = cx
        .svg_renderer()
        .render_single_frame(image.bytes(), 1.)
        .map_err(|error| error.to_string())?;
    let size = drawn.size(0);
    let mut pixels = drawn.as_bytes(0).ok_or("The drawing is empty")?.to_vec();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, size.width.0 as u32, size.height.0 as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&pixels))
        .map_err(|error| error.to_string())?;
    Ok(Image::from_bytes(ImageFormat::Png, bytes))
}

pub struct Lightbox {
    model: Entity<Model>,
    picture: Picture,
    zoomed: bool,
    copied: bool,
    focus: FocusHandle,
    revert: Task<()>,
}

impl EventEmitter<DismissEvent> for Lightbox {}

impl Focusable for Lightbox {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Lightbox {
    pub fn new(model: Entity<Model>, picture: Picture, cx: &mut Context<Self>) -> Self {
        Self {
            model,
            picture,
            zoomed: false,
            copied: false,
            focus: cx.focus_handle(),
            revert: Task::ready(()),
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        // Pasting elsewhere takes pixels, so a drawing is copied as PNG.
        let picture = match self.picture.image.format() {
            ImageFormat::Svg => match as_png(&self.picture.image, cx) {
                Ok(image) => image,
                Err(error) => {
                    self.model.update(cx, |model, cx| {
                        model.act(cx, |store| store.toast_error(error))
                    });
                    return;
                }
            },
            _ => (*self.picture.image).clone(),
        };
        cx.write_to_clipboard(ClipboardItem::new_image(&picture));
        self.copied = true;
        self.revert = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1200))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            });
        });
        cx.notify();
    }

    fn download(&mut self, cx: &mut Context<Self>) {
        let image = self.picture.image.clone();
        let name = image_file_name(self.picture.filename.as_deref(), image.format().extension());
        let folder = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(std::path::PathBuf::from)
            .unwrap_or_default()
            .join("Downloads");
        let receiver = cx.prompt_for_new_path(&folder, Some(&name));
        let model = self.model.clone();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let written = std::fs::write(&path, image.bytes());
            model.update(cx, |model, cx| {
                model.act(cx, |store| match written {
                    Ok(()) => {
                        let text = store.tr("download.saved");
                        store.toast_success(text);
                    }
                    Err(error) => store.toast_error(error.to_string()),
                })
            });
        })
        .detach();
    }

    fn tool(id: &'static str, icon: &str, label: &'static str) -> Stateful<Div> {
        let color = white().opacity(0.85);
        widgets::with_tooltip(
            div()
                .id(id)
                .size(dp(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(dp(8.))
                .cursor_pointer()
                .hover(|s| s.bg(white().opacity(0.15)))
                .child(widgets::icon(icon, 16., color)),
            label,
        )
    }
}

impl Render for Lightbox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = &self.model.read(cx).store;
        let zoom_label = store.tr(if self.zoomed {
            "image.fit"
        } else {
            "image.actualSize"
        });
        let copy_label = store.tr(if self.copied {
            "common.copied"
        } else {
            "image.copy"
        });
        let download_label = store.tr("image.download");
        let close_label = store.tr("common.close");
        let zoomed = self.zoomed;

        // The picture's own size is its pixel size in design pixels, as a browser shows it.
        let scale = window.rem_size() / px(16.);
        let natural = self
            .picture
            .image
            .clone()
            .use_render_image(window, cx)
            .map(|render| {
                // A drawing is rasterized finer than its size; a picture is not.
                let fine = match self.picture.image.format() {
                    ImageFormat::Svg => SMOOTH_SVG_SCALE_FACTOR,
                    _ => 1.,
                };
                let size = render.size(0);
                (
                    size.width.0 as f32 * scale / fine,
                    size.height.0 as f32 * scale / fine,
                )
            });
        let viewport = window.viewport_size();
        let picture = natural.map(|(width, height)| {
            let fit = if zoomed {
                1.0
            } else {
                (f32::from(viewport.width) * 0.92 / width)
                    .min(f32::from(viewport.height) * 0.86 / height)
                    .min(1.0)
            };
            img(self.picture.image.clone())
                .flex_none()
                .w(px(width * fit))
                .h(px(height * fit))
                .rounded(dp(8.))
        });

        div()
            .id("lightbox")
            .absolute()
            .inset_0()
            .occlude()
            .track_focus(&self.focus)
            .bg(black().opacity(0.8))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(DismissEvent);
                }
            }))
            .child(
                div()
                    .id("lightbox-stage")
                    .size_full()
                    .overflow_scroll()
                    .child(
                        // Grows with a picture larger than the window, so all of it can be reached.
                        div()
                            .id("lightbox-backdrop")
                            .min_w_full()
                            .min_h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .p(dp(40.))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
                            .children(picture.map(|picture| {
                                div()
                                    .id("lightbox-picture")
                                    .flex_none()
                                    .shadow_2xl()
                                    .map(|d| {
                                        if zoomed {
                                            d.cursor(CursorStyle::Arrow)
                                        } else {
                                            d.cursor_pointer()
                                        }
                                    })
                                    .child(picture)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.zoomed = !this.zoomed;
                                        cx.notify();
                                    }))
                            })),
                    ),
            )
            .child(
                div()
                    .id("lightbox-tools")
                    .absolute()
                    .top(dp(12.))
                    .right(dp(12.))
                    .occlude()
                    .flex()
                    .gap(dp(2.))
                    .p(dp(4.))
                    .rounded(dp(12.))
                    .border_1()
                    .border_color(white().opacity(0.15))
                    .bg(black().opacity(0.7))
                    .child(
                        Self::tool(
                            "lightbox-zoom",
                            if zoomed { "zoom-out" } else { "zoom-in" },
                            zoom_label,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.zoomed = !this.zoomed;
                            cx.notify();
                        })),
                    )
                    .child(
                        Self::tool(
                            "lightbox-copy",
                            if self.copied { "check" } else { "copy" },
                            copy_label,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
                    )
                    .child(
                        Self::tool("lightbox-download", "download", download_label)
                            .on_click(cx.listener(|this, _, _, cx| this.download(cx))),
                    )
                    .child(
                        Self::tool("lightbox-close", "x", close_label)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    ),
            )
    }
}

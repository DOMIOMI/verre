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

/// A picture's own size in design pixels, which is its pixel size, as a browser shows it. None
/// until it is decoded.
pub fn natural(image: &Arc<Image>, window: &mut Window, cx: &mut App) -> Option<(f32, f32)> {
    let render = image.clone().use_render_image(window, cx)?;
    // A drawing is rasterized finer than its size; a picture is not.
    let fine = match image.format() {
        ImageFormat::Svg => SMOOTH_SVG_SCALE_FACTOR,
        _ => 1.,
    };
    let size = render.size(0);
    let (width, height) = (size.width.0 as f32 / fine, size.height.0 as f32 / fine);
    (width > 0. && height > 0.).then_some((width, height))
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

/// Sizes in window pixels: the stage, the picture at its own size and the room around it.
#[derive(Clone, Copy)]
struct Layout {
    stage: Size<f32>,
    natural: Size<f32>,
    room: f32,
}

pub struct Lightbox {
    model: Entity<Model>,
    picture: Picture,
    zoomed: bool,
    copied: bool,
    scroll: ScrollHandle,
    /// Where the button went down on the picture, and the place the view had then.
    drag: Option<(Point<Pixels>, Point<Pixels>)>,
    dragged: bool,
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
            scroll: ScrollHandle::new(),
            drag: None,
            dragged: false,
            focus: cx.focus_handle(),
            revert: Task::ready(()),
        }
    }

    /// Switches between fitted and actual size, keeping the point `at` of the picture, 0 to 1 each
    /// way, in the middle.
    fn zoom(&mut self, at: Point<f32>, layout: Layout, cx: &mut Context<Self>) {
        self.zoomed = !self.zoomed;
        let offset = if self.zoomed {
            let along = |stage: f32, size: f32, at: f32| {
                let content = stage.max(size + layout.room);
                let middle = (content - size) / 2. + size * at - stage / 2.;
                px(-middle.clamp(0., content - stage))
            };
            let (stage, natural) = (layout.stage, layout.natural);
            point(
                along(stage.width, natural.width, at.x),
                along(stage.height, natural.height, at.y),
            )
        } else {
            point(px(0.), px(0.))
        };
        self.scroll.set_offset(offset);
        cx.notify();
    }

    /// Moves the picture with the pointer.
    fn drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((from, offset)) = self.drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        let moved = event.position - from;
        self.dragged |= f32::from(moved.x).hypot(f32::from(moved.y)) > 4.;
        if self.dragged {
            let max = self.scroll.max_offset();
            self.scroll.set_offset(point(
                (offset.x + moved.x).clamp(-max.x, px(0.)),
                (offset.y + moved.y).clamp(-max.y, px(0.)),
            ));
            cx.notify();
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

        let scale = window.rem_size() / px(16.);
        let natural = natural(&self.picture.image, window, cx)
            .map(|(width, height)| (width * scale, height * scale));
        let viewport = window.viewport_size();
        let stage = viewport.map(f32::from);
        let room = 80. * scale;
        let layout = natural.map(|(width, height)| Layout {
            stage,
            natural: size(width, height),
            room,
        });
        let fit = layout.map(|layout| {
            (stage.width * 0.92 / layout.natural.width)
                .min(stage.height * 0.86 / layout.natural.height)
                .min(1.0)
        });
        // The part of a picture under the pointer, as `zoom` takes it.
        let part = move |at: Point<Pixels>| {
            let (Some(layout), Some(fit)) = (layout, fit) else {
                return point(0.5, 0.5);
            };
            let along = |at: Pixels, stage: f32, size: f32| {
                ((f32::from(at) - (stage - size * fit) / 2.) / (size * fit)).clamp(0., 1.)
            };
            point(
                along(at.x, stage.width, layout.natural.width),
                along(at.y, stage.height, layout.natural.height),
            )
        };
        let content = layout.filter(|_| zoomed).map(|layout| {
            size(
                px(stage.width.max(layout.natural.width + room)),
                px(stage.height.max(layout.natural.height + room)),
            )
        });
        let picture = natural.map(|(width, height)| {
            let fit = if zoomed { 1.0 } else { fit.unwrap_or(1.0) };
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
            .on_mouse_move(cx.listener(|this, event, _, cx| this.drag(event, cx)))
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
                    .track_scroll(&self.scroll)
                    .child(
                        // Grows with a picture larger than the window, so all of it can be reached.
                        div()
                            .id("lightbox-backdrop")
                            .map(|d| match content {
                                Some(content) => d.w(content.width).h(content.height),
                                None => d.size_full(),
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !std::mem::take(&mut this.dragged) {
                                    cx.emit(DismissEvent)
                                }
                            }))
                            .children(picture.map(|picture| {
                                div()
                                    .id("lightbox-picture")
                                    .flex_none()
                                    .shadow_2xl()
                                    .map(|d| {
                                        if zoomed {
                                            d.cursor(CursorStyle::OpenHand)
                                        } else {
                                            d.cursor_pointer()
                                        }
                                    })
                                    .child(picture)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, event: &MouseDownEvent, _, _| {
                                            this.dragged = false;
                                            this.drag = this
                                                .zoomed
                                                .then(|| (event.position, this.scroll.offset()));
                                        }),
                                    )
                                    .on_click(cx.listener(
                                        move |this, event: &ClickEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.drag = None;
                                            if !std::mem::take(&mut this.dragged)
                                                && let Some(layout) = layout
                                            {
                                                this.zoom(part(event.position()), layout, cx);
                                            }
                                        },
                                    ))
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
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(layout) = layout {
                                this.zoom(point(0.5, 0.5), layout, cx);
                            }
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

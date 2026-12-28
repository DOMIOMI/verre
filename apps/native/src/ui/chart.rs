//! A `visualize` block (`Visualization.tsx`, `ChartFigure.tsx`): the charts read from an HTML
//! file of the workspace, drawn natively. The file is only read as text.

use std::{collections::HashMap, rc::Rc};

use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    chart::{self, Chart, Geometry, Kind, PLOT_EXTRA, PLOT_TOP},
    markdown::{LinkTarget, split_line},
};
use verre_proto::rpc::{FilePreviewContent, WorkspaceFileResult};

use super::{
    markdown::Links,
    widgets::{self, dp},
};
use crate::{rich::SERIES, theme};

/// Previews kept; past this they are read again.
const KEPT: usize = 32;

#[derive(Clone)]
enum Preview {
    Loading,
    Charts(Rc<[Rc<Chart>]>),
    /// The translation key of what went wrong.
    Failed(&'static str),
}

#[derive(Default)]
struct Previews(HashMap<(String, String), Preview>);

impl Global for Previews {}

#[derive(Clone, Copy)]
pub struct Visual<'a> {
    pub path: &'a str,
    pub title: Option<&'a str>,
    pub wide: bool,
}

/// Reads the file once, after this frame.
fn load(links: &Links, key: (String, String), cx: &mut App) {
    let previews = &mut cx.default_global::<Previews>().0;
    if previews.len() >= KEPT {
        previews.retain(|_, preview| matches!(preview, Preview::Loading));
    }
    previews.insert(key.clone(), Preview::Loading);
    let model = links.model.clone();
    cx.defer(move |cx| {
        let params = serde_json::json!({"cwd": key.0, "path": key.1, "workspaceOnly": true});
        let receiver = model.update(cx, |model, cx| {
            model.ask::<WorkspaceFileResult>(cx, "workspace.readFile", params)
        });
        cx.spawn(async move |cx| {
            let preview = match receiver.await {
                Ok(Ok(result)) => match result.content {
                    FilePreviewContent::Text {
                        truncated: true, ..
                    } => Preview::Failed("preview.truncated"),
                    FilePreviewContent::Text { text, .. } => match chart::read_charts(&text) {
                        Some(charts) => Preview::Charts(charts.into_iter().map(Rc::new).collect()),
                        None => Preview::Failed("visualization.unavailable"),
                    },
                    _ => Preview::Failed("visualization.unavailable"),
                },
                _ => Preview::Failed("preview.loadFailed"),
            };
            cx.update(|cx| {
                cx.default_global::<Previews>().0.insert(key, preview);
                cx.refresh_windows();
            });
        })
        .detach();
    });
}

/// The block for `visual`, drawn under `id` within one view.
pub fn block(
    links: &Links,
    visual: Visual,
    id: (EntityId, usize),
    streaming: bool,
    _window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = format!("visual:{}:{}", id.0.as_u64(), id.1);
    let relative = links
        .cwd
        .as_deref()
        .and_then(|cwd| Some((cwd.to_owned(), chart::relative_html(cwd, visual.path)?)));
    let preview = match &relative {
        None => Preview::Failed("visualization.outside"),
        Some(_) if streaming => Preview::Loading,
        Some(key) => match cx.try_global::<Previews>().and_then(|p| p.0.get(key)) {
            Some(preview) => preview.clone(),
            None => {
                load(links, key.clone(), cx);
                Preview::Loading
            }
        },
    };
    let muted = theme::color(cx, "mutedForeground");
    let store = &links.model.read(cx).store;
    let expand = store.tr("image.expand");
    let retry = store.tr("common.retry");
    let note = |text: &str| div().text_xs().text_color(muted).child(store.tr(text));
    let body = match &preview {
        Preview::Loading => note("common.loading").into_any_element(),
        Preview::Failed(key) => {
            let again = relative.clone().filter(|_| *key == "preview.loadFailed");
            div()
                .flex()
                .gap(dp(8.))
                .child(note(key))
                .children(again.map(|relative| {
                    div()
                        .id(SharedString::from(format!("{id}:retry")))
                        .text_xs()
                        .underline()
                        .cursor_pointer()
                        .text_color(muted)
                        .child(retry)
                        .on_click(move |_, window, cx| {
                            cx.default_global::<Previews>().0.remove(&relative);
                            window.refresh();
                        })
                }))
                .into_any_element()
        }
        Preview::Charts(_) => Empty.into_any_element(),
    };
    let charts = match preview {
        Preview::Charts(charts) => Some(charts),
        _ => None,
    };
    let shown = relative.map_or_else(|| visual.path.to_owned(), |(_, path)| path);
    let target = split_line(&shown);
    let (opener, opened) = (links.clone(), target.clone());
    let (menu, listed) = (links.clone(), target);
    let dialog_title: SharedString = visual
        .title
        .map(str::to_owned)
        .unwrap_or_else(|| {
            visual
                .path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(visual.path)
                .to_owned()
        })
        .into();
    let wide = visual.wide;
    let footer = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(dp(8.))
        .text_xs()
        .text_color(muted)
        .child(
            div()
                .id(SharedString::from(format!("{id}:file")))
                .px(dp(5.))
                .rounded(dp(5.))
                .bg(theme::color(cx, "muted"))
                .font_family(super::rows::mono(cx))
                .cursor_pointer()
                .child(shown.clone())
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(move |event, _, cx| {
                    let modifiers = event.modifiers();
                    opener.open_file(&opened, modifiers.control || modifiers.platform, cx);
                })
                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    menu.menu(
                        event.position,
                        LinkTarget::File(listed.clone()),
                        shown.clone(),
                        cx,
                    );
                }),
        )
        .children(visual.title.map(|title| div().child(title.to_owned())))
        .children(charts.clone().map(|charts| {
            let id = id.clone();
            div()
                .id(SharedString::from(format!("{id}:expand")))
                .flex()
                .items_center()
                .gap(dp(4.))
                .cursor_pointer()
                .hover(|s| s.text_color(theme::color(cx, "foreground")))
                .child(widgets::icon("expand", 12., muted))
                .child(expand)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(move |_, window, cx| {
                    let (charts, title, id) = (charts.clone(), dialog_title.clone(), id.clone());
                    window.open_dialog(cx, move |dialog, window, cx| {
                        let zoom = f32::from(window.rem_size()) / 16.;
                        let width = if wide { 1024. } else { 768. } * zoom;
                        let viewport = window.viewport_size();
                        let id = format!("{id}:dialog");
                        dialog
                            .title(title.clone())
                            .w(px(width).min(viewport.width - px(32.)))
                            .child(
                                div()
                                    .id("charts")
                                    .max_h(viewport.height * 0.7)
                                    .overflow_y_scroll()
                                    .child(figures(&charts, &id, window, cx)),
                            )
                    });
                })
        }));
    div()
        .w_full()
        .min_w_0()
        .my(dp(4.))
        .flex()
        .flex_col()
        .gap(dp(8.))
        .child(match &charts {
            Some(charts) => figures(charts, &id, _window, cx),
            None => body,
        })
        .child(footer)
        .into_any_element()
}

fn figures(charts: &[Rc<Chart>], id: &str, window: &mut Window, cx: &mut App) -> AnyElement {
    let charts: Vec<_> = charts
        .iter()
        .enumerate()
        .map(|(at, chart)| figure(chart.clone(), format!("{id}:{at}").into(), window, cx))
        .collect();
    div()
        .flex()
        .flex_col()
        .gap(dp(24.))
        .min_w_0()
        .children(charts)
        .into_any_element()
}

struct Figure {
    selected: usize,
    /// Where the drawing was last painted, to read the pointer and lay out the next frame.
    bounds: Bounds<Pixels>,
    focus: FocusHandle,
}

fn series_color(at: usize, dark: bool) -> Hsla {
    rgb(SERIES[at % SERIES.len()][usize::from(dark)]).into()
}

/// The text of `value`, `dash` for none.
fn value_text(chart: &Chart, value: Option<f64>, locale: &str) -> String {
    value.map_or_else(|| "—".into(), |v| chart.format.format(v, locale))
}

fn figure(chart: Rc<Chart>, id: SharedString, window: &mut Window, cx: &mut App) -> AnyElement {
    let last = chart.labels.len() - 1;
    let state = window.use_keyed_state(ElementId::Name(id.clone()), cx, |_, cx| Figure {
        selected: last,
        bounds: Bounds::default(),
        focus: cx.focus_handle().tab_stop(true),
    });
    let (selected, bounds, focus) = {
        let figure = state.read(cx);
        (
            figure.selected.min(last),
            figure.bounds,
            figure.focus.clone(),
        )
    };
    let zoom = f32::from(window.rem_size()) / 16.;
    let width = f32::from(bounds.size.width) / zoom;
    let locale = sys_locale::get_locale().unwrap_or_else(|| "en-US".into());
    let ticks: Vec<String> = Geometry::ticks(&chart)
        .iter()
        .map(|&v| chart.format.format(v, &locale))
        .collect();
    let tick_chars = ticks.iter().map(|t| t.chars().count()).max().unwrap_or(0);
    let geometry = Geometry::new(&chart, width, tick_chars);
    let muted = theme::color(cx, "mutedForeground");
    let foreground = theme::color(cx, "foreground");
    let background = theme::color(cx, "background");
    let dark = cx.theme().is_dark();

    let painted = {
        let (chart, state) = (chart.clone(), state.clone());
        canvas(
            move |new, _, cx| {
                if state.read(cx).bounds != new {
                    let state = state.clone();
                    cx.defer(move |cx| {
                        state.update(cx, |figure, cx| {
                            figure.bounds = new;
                            cx.notify();
                        });
                    });
                }
            },
            move |bounds, (), window, cx| {
                if width <= 0. {
                    return;
                }
                let style = Style {
                    muted,
                    background,
                    dark,
                    zoom,
                };
                paint(
                    &chart, &geometry, &ticks, selected, bounds, style, window, cx,
                );
            },
        )
        .size_full()
    };
    let pick = {
        let state = state.clone();
        move |x: Pixels, cx: &mut App| {
            state.update(cx, |figure, cx| {
                let offset = f32::from(x - figure.bounds.left()) / zoom;
                let next = geometry.pick(offset);
                if figure.selected != next {
                    figure.selected = next;
                    cx.notify();
                }
            });
        }
    };
    let (moved, pressed) = (pick.clone(), pick);
    let keys = state.clone();
    let focused = focus.clone();
    // What a screen reader says for the selected point: its label, then each series.
    let spoken = std::iter::once(chart.labels[selected].clone())
        .chain(chart.series.iter().map(|series| {
            let value = value_text(&chart, series.values[selected], &locale);
            format!("{} {value}", series.name)
        }))
        .collect::<Vec<_>>()
        .join(", ");
    let plot = div()
        .id(SharedString::from(format!("{id}:plot")))
        .role(Role::Slider)
        .aria_label(format!("{} · {}", chart.title, chart.axis))
        .aria_value(spoken)
        .aria_numeric_value(selected as f64)
        .aria_min_numeric_value(0.)
        .aria_max_numeric_value(last as f64)
        .track_focus(&focus)
        .w_full()
        .h(dp(geometry.height + PLOT_EXTRA))
        .mt(dp(12.))
        .cursor_crosshair()
        .rounded(dp(2.))
        .when(
            focus.is_focused(window) && window.last_input_was_keyboard(),
            |d| d.border_2().border_color(theme::color(cx, "ring")),
        )
        .on_mouse_move(move |event, _, cx| moved(event.position.x, cx))
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            window.prevent_default();
            window.focus(&focused, cx);
            pressed(event.position.x, cx);
        })
        .on_key_down(move |event, _, cx| {
            let next = match event.keystroke.key.as_str() {
                "home" => 0,
                "end" => last,
                "left" | "down" => selected.saturating_sub(1),
                "right" | "up" => (selected + 1).min(last),
                _ => return,
            };
            cx.stop_propagation();
            keys.update(cx, |figure, cx| {
                figure.selected = next;
                cx.notify();
            });
        })
        .child(painted);

    let readout = chart.series.iter().enumerate().map(|(at, series)| {
        div()
            .flex_1()
            .min_w(dp(224.))
            .max_w_full()
            .flex()
            .items_center()
            .gap(dp(8.))
            .child(
                div()
                    .size(dp(8.))
                    .flex_none()
                    .rounded_full()
                    .bg(series_color(at, dark)),
            )
            .child(div().min_w_0().truncate().child(series.name.clone()))
            .child(
                div()
                    .ml_auto()
                    .font_weight(FontWeight::MEDIUM)
                    .child(value_text(&chart, series.values[selected], &locale)),
            )
    });
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .child(chart.title.clone()),
        )
        .when(!chart.description.is_empty(), |d| {
            d.child(
                div()
                    .mt(dp(2.))
                    .text_xs()
                    .text_color(muted)
                    .child(chart.description.clone()),
            )
        })
        .child(plot)
        .child(
            div()
                .mt(dp(4.))
                .flex()
                .gap(dp(4.))
                .text_xs()
                .text_color(muted)
                .child(format!("{} ·", chart.axis))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(foreground)
                        .child(chart.labels[selected].clone()),
                ),
        )
        .child(
            div()
                .mt(dp(6.))
                .flex()
                .flex_wrap()
                .gap_x(dp(20.))
                .gap_y(dp(6.))
                .text_xs()
                .children(readout),
        )
        .into_any_element()
}

#[derive(Clone, Copy)]
struct Style {
    muted: Hsla,
    background: Hsla,
    dark: bool,
    zoom: f32,
}

#[allow(clippy::too_many_arguments)]
fn paint(
    chart: &Chart,
    geometry: &Geometry,
    ticks: &[String],
    selected: usize,
    bounds: Bounds<Pixels>,
    style: Style,
    window: &mut Window,
    cx: &mut App,
) {
    let z = style.zoom;
    let at = |x: f32, y: f32| bounds.origin + point(px(x * z), px(y * z));
    let area = |x: f32, y: f32, w: f32, h: f32| Bounds::new(at(x, y), size(px(w * z), px(h * z)));
    let font = window.text_style().font();
    // Text whose baseline is at `y`, `anchor` of the way along it at `x`.
    let text = |value: &str, x: f32, y: f32, anchor: f32, window: &mut Window, cx: &mut App| {
        let run = TextRun {
            len: value.len(),
            font: font.clone(),
            color: style.muted,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let size = px(11. * z);
        let line = window.text_system().shape_line(
            SharedString::from(value.to_owned()),
            size,
            &[run],
            None,
        );
        let height = px(14. * z);
        let above = (height - line.ascent - line.descent) / 2. + line.ascent;
        let origin = at(x, y) - point(line.width() * anchor, above);
        let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
    };

    for (value, label) in Geometry::ticks(chart).into_iter().zip(ticks) {
        let y = geometry.y(value);
        window.paint_quad(fill(
            area(geometry.left, y, geometry.span, 1.),
            style.muted.opacity(0.21),
        ));
        text(label, geometry.left - 8., y + 4., 1., window, cx);
    }
    let count = chart.labels.len();
    for index in geometry.labelled() {
        let anchor = if count == 1 {
            0.5
        } else if index == count - 1 {
            1.
        } else if index == 0 {
            0.
        } else {
            0.5
        };
        let label = chart::short_label(&chart.labels[index]);
        let y = geometry.height + 32.;
        text(&label, geometry.x(index), y, anchor, window, cx);
    }
    let cursor = geometry.x(selected);
    let mut y = PLOT_TOP;
    while y < geometry.height + PLOT_TOP {
        let dash = 3f32.min(geometry.height + PLOT_TOP - y);
        window.paint_quad(fill(
            area(cursor - 0.5, y, 1., dash),
            style.muted.opacity(0.55),
        ));
        y += 6.;
    }
    let bar = geometry.step * 0.75 / chart.series.len() as f32;
    for (number, series) in chart.series.iter().enumerate() {
        let color = series_color(number, style.dark);
        if chart.kind == Kind::Line {
            let mut path = PathBuilder::stroke(px(2. * z));
            let mut drawing = false;
            let mut any = false;
            for (index, value) in series.values.iter().enumerate() {
                match value {
                    Some(value) => {
                        let to = at(geometry.x(index), geometry.y(*value));
                        if drawing {
                            path.line_to(to);
                            any = true;
                        } else {
                            path.move_to(to);
                        }
                        drawing = true;
                    }
                    None => drawing = false,
                }
            }
            if any && let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        }
        for (index, value) in series.values.iter().enumerate() {
            let Some(value) = *value else { continue };
            let x = geometry.x(index);
            if chart.kind == Kind::Bar {
                let (top, zero) = (geometry.y(value.max(0.)), geometry.y(0.));
                let left = x + (number as f32 - chart.series.len() as f32 / 2.) * bar;
                let height = (zero - geometry.y(value)).abs();
                window.paint_quad(fill(
                    area(left, top, bar * 0.94, height),
                    color.opacity(if index == selected { 1. } else { 0.72 }),
                ));
                continue;
            }
            let near = |at: Option<usize>| {
                at.and_then(|at| series.values.get(at))
                    .is_some_and(Option::is_some)
            };
            // Crowded points are left to the line, unless one stands alone.
            if index != selected
                && geometry.step < 12.
                && (near(Some(index + 1)) || near(index.checked_sub(1)))
            {
                continue;
            }
            let radius = if index == selected { 4.5 } else { 3. };
            let y = geometry.y(value);
            window.paint_quad(quad(
                area(x - radius, y - radius, radius * 2., radius * 2.),
                px(radius * z),
                color,
                px(1.25 * z),
                style.background,
                BorderStyle::default(),
            ));
        }
    }
}

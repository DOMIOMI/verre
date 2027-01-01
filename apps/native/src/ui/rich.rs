//! Formulas and diagrams inside Markdown views (`Markdown.tsx`, `MermaidBlock.tsx`): the text
//! view's plugins, what they draw and the caches behind it. Formulas are laid out here and
//! kept; diagrams are laid out and rasterized off the UI thread. Anything that cannot be drawn
//! yet, or at all, shows its source.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    hash::Hash,
    ops::Range,
    sync::Arc,
};

use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    menu::PopupMenuItem,
    text::{
        InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode, MarkdownParseContext,
        MarkdownPlugin, markdown_ast as mdast,
    },
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{
    markdown::{FileTarget, LinkTarget, VISUALIZATION},
    math, outline,
};

use super::{
    chart, lightbox,
    markdown::Links,
    picture,
    widgets::{self, dp},
};
use crate::{
    rich::{self, Palette},
    theme,
};

/// Formulas and diagrams kept drawn, as many formulas as the web app keeps.
const KEPT_FORMULAS: usize = 512;
const KEPT_DIAGRAMS: usize = 48;
/// Widths a diagram is kept rasterized at: two panes may each show it.
const KEPT_PICTURES: usize = 2;
/// KaTeX sets its letters a little larger than the text around them.
const MATH_SCALE: f32 = 1.21;
/// Deeply nested diagrams need more stack than a worker thread has.
const DIAGRAM_STACK: usize = 16 << 20;

/// The most recently made entries of a map.
struct Kept<K, V> {
    entries: HashMap<K, V>,
    order: VecDeque<K>,
}

impl<K, V> Default for Kept<K, V> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }
}

impl<K: Clone + Eq + Hash, V> Kept<K, V> {
    /// Adds an entry and returns those pushed out by it.
    fn insert(&mut self, key: K, value: V, limit: usize) -> Vec<V> {
        if self.entries.insert(key.clone(), value).is_none() {
            self.order.push_back(key);
        }
        let mut out = Vec::new();
        while self.order.len() > limit {
            if let Some(old) = self.order.pop_front() {
                out.extend(self.entries.remove(&old));
            }
        }
        out
    }
}

#[derive(Clone)]
struct Set {
    image: Arc<RenderImage>,
    width: f32,
    height: f32,
    baseline: f32,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct FormulaKey {
    tex: String,
    display: bool,
    /// Tenths of a pixel.
    size: u32,
    color: [u8; 4],
}

#[derive(Clone)]
enum Diagram {
    Drawing,
    Drawn {
        layout: Arc<Layout>,
        pictures: Vec<Picture>,
    },
    Failed(SharedString),
}

/// A diagram laid out, to be rasterized at the size it is shown.
struct Layout {
    tree: ParsedSvg,
    svg: String,
    width: f32,
    height: f32,
}

/// A diagram's pixels at one width; none while they are made.
#[derive(Clone)]
struct Picture {
    width: u32,
    drawing: bool,
    image: Option<Arc<RenderImage>>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct DiagramKey {
    source: Arc<str>,
    palette: Palette,
}

/// One block of one text view.
type BlockKey = (EntityId, usize);

#[derive(Default)]
struct Drawings {
    formulas: Kept<FormulaKey, Result<Set, SharedString>>,
    diagrams: Kept<DiagramKey, Diagram>,
    /// Diagram blocks switched to their source.
    sources: HashSet<BlockKey>,
    /// The selected part of each text view's source.
    selected: HashMap<EntityId, Range<usize>>,
    /// Blocks still being drawn or read, whose height will change.
    waiting: HashSet<BlockKey>,
}

impl Global for Drawings {}

/// Notes whether a block of a view stands in for something that is not ready.
pub(super) fn set_waiting(key: BlockKey, waiting: bool, cx: &mut App) {
    if waiting {
        cx.default_global::<Drawings>().waiting.insert(key);
    } else if cx.has_global::<Drawings>() {
        cx.global_mut::<Drawings>().waiting.remove(&key);
    }
}

/// Whether nothing in `view` is still being drawn or read.
pub(super) fn is_settled(view: EntityId, cx: &App) -> bool {
    cx.try_global::<Drawings>()
        .is_none_or(|drawings| drawings.waiting.iter().all(|(of, _)| *of != view))
}

/// Notes what part of a view's source is selected, so what is drawn there can be tinted: the
/// view's own highlights pass over drawn objects.
pub fn set_selected(view: EntityId, range: Option<Range<usize>>, cx: &mut App) {
    let drawings = cx.default_global::<Drawings>();
    match range {
        Some(range) => drawings.selected.insert(view, range),
        None => drawings.selected.remove(&view),
    };
}

fn tint(view: EntityId, node: &MarkdownNode, cx: &App) -> Option<Hsla> {
    let selected = cx.try_global::<Drawings>()?.selected.get(&view)?;
    let source = node.source_range()?;
    (selected.start < source.end && selected.end > source.start)
        .then(|| theme::color(cx, "primary").opacity(0.28))
}

/// What the block plugin claimed.
enum Block {
    /// The source as typed and its TeX.
    Formula {
        raw: String,
        tex: String,
    },
    Diagram(Arc<str>),
    Chart {
        path: String,
        title: Option<String>,
        wide: bool,
    },
    /// A line of pictures.
    Pictures(Vec<picture::Named>),
}

/// The source of a math node: a wrapped formula holds it as its value.
fn formula_source(value: &str, node: Option<&str>) -> Option<String> {
    if math::delimited(value).is_some() {
        return Some(value.trim().to_owned());
    }
    // Math the display rewrite did not wrap, such as inside a link's label.
    let node = node?;
    (math::inline_len(node, 0) == Some(node.len())).then(|| node.to_owned())
}

struct InlineMath {
    view: EntityId,
    links: Links,
}

impl MarkdownPlugin for InlineMath {
    fn name(&self) -> &str {
        "verre-math"
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::InlineMath(math) = node else {
            return None;
        };
        let raw = formula_source(&math.value, cx.node_source(node))?;
        Some(
            MarkdownNode::new("verre-math", raw.clone())
                .text(raw.clone())
                .markdown(raw),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let raw = node.data::<String>()?;
        let (tex, display) = math::delimited(raw)?;
        let size = f32::from(context.font_size()) * MATH_SCALE;
        // Failing leaves the source in the line.
        let set = formula(tex, display, size, context.text_style().color, window, cx).ok()?;
        let element = div()
            .w(px(set.width))
            .h(px(set.height))
            .when_some(tint(self.view, node, cx), |d, color| d.bg(color))
            .child(img(ImageSource::Render(set.image.clone())).size_full())
            .on_mouse_down(MouseButton::Right, latex_menu(&self.links, tex));
        Some(InlineElement::new(element).with_baseline(px(set.baseline)))
    }
}

/// The labels `outline` writes for lists the kit cannot number.
struct ListMarks;

impl MarkdownPlugin for ListMarks {
    fn name(&self) -> &str {
        "verre-mark"
    }

    fn parse(&self, node: &mdast::Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::InlineCode(code) = node else {
            return None;
        };
        let label = outline::list_mark(&code.value)?;
        Some(
            MarkdownNode::new("verre-mark", label.to_owned())
                .text("")
                .markdown(""),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let label = node.data::<String>()?.clone();
        let element = div()
            .pr(dp(6.))
            .text_size(context.font_size())
            .text_color(theme::color(cx, "foreground").opacity(0.85))
            .child(SharedString::from(label));
        Some(InlineElement::new(element))
    }
}

/// The right-click menu of a formula.
fn latex_menu(
    links: &Links,
    tex: &str,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let (links, tex) = (links.clone(), tex.to_owned());
    move |event, window, cx| {
        cx.stop_propagation();
        window.prevent_default();
        let label = links.model.read(cx).store.tr("common.copyLatex");
        let (model, tex) = (links.model.clone(), tex.clone());
        links.show(event.position, cx, move |menu| {
            let (model, tex) = (model.clone(), tex.clone());
            menu.item(
                PopupMenuItem::new(label)
                    .icon(widgets::lucide("copy"))
                    .on_click(move |_, _, cx| super::actions::copy(&model, &tex, cx)),
            )
        });
    }
}

/// The formula set in `color`, from the cache or made now; it takes well under a frame.
fn formula(
    tex: &str,
    display: bool,
    size: f32,
    color: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> Result<Set, SharedString> {
    let color = Rgba::from(color);
    let key = FormulaKey {
        tex: tex.to_owned(),
        display,
        size: (size * 10.).round() as u32,
        color: [color.r, color.g, color.b, color.a].map(|c| (c * 255.).round() as u8),
    };
    if let Some(kept) = cx.default_global::<Drawings>().formulas.entries.get(&key) {
        return kept.clone();
    }
    let renderer = cx.svg_renderer();
    let made = rich::formula(tex, display, size, [color.r, color.g, color.b, color.a])
        .and_then(|formula| {
            let image = renderer
                .render_single_frame(formula.svg.as_bytes(), 1.)
                .map_err(|error| error.to_string())?;
            Ok(Set {
                image,
                width: formula.width,
                height: formula.height,
                baseline: formula.baseline,
            })
        })
        .map_err(SharedString::from);
    let dropped = cx
        .default_global::<Drawings>()
        .formulas
        .insert(key, made.clone(), KEPT_FORMULAS);
    for set in dropped.into_iter().flatten() {
        cx.drop_image(set.image, Some(window));
    }
    made
}

fn hex(color: Hsla, under: Rgba) -> String {
    let color = under.blend(Rgba::from(color));
    let byte = |c: f32| (c * 255.).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        byte(color.r),
        byte(color.g),
        byte(color.b)
    )
}

/// The theme as a diagram takes it: opaque colours, the variables of the web's diagram styles.
fn palette(cx: &App) -> Palette {
    let background = Rgba::from(theme::color(cx, "background"));
    let on = |role: &str| hex(theme::color(cx, role), background);
    let sans = cx.theme().font_family.clone();
    let cjk = theme::cjk_fonts(cx).iter().map(String::as_str);
    Palette {
        sans: rich::font_list([sans.as_ref(), "Inter"]),
        cjk: rich::font_list(cjk.chain(["Hiragino Sans GB", sans.as_ref()])),
        dark: theme::is_dark(cx),
        background: on("background"),
        card: on("card"),
        foreground: on("foreground"),
        muted: on("muted"),
        muted_foreground: on("mutedForeground"),
        border: on("border"),
        primary: on("primary"),
        destructive: hex(cx.theme().danger, background),
    }
}

/// Runs `draw` off the UI thread with room for deep nesting.
fn draw_aside<T: Send + 'static>(
    draw: impl FnOnce() -> Result<T, String> + Send + 'static,
    cx: &App,
) -> Task<Result<T, String>> {
    cx.background_executor().spawn(async move {
        std::thread::Builder::new()
            .stack_size(DIAGRAM_STACK)
            .spawn(draw)
            .map_err(|error| error.to_string())?
            .join()
            .map_err(|_| String::new())?
    })
}

/// The diagram for `source`, starting it off the UI thread when it is new.
fn diagram(source: &Arc<str>, cx: &mut App) -> (DiagramKey, Diagram) {
    let key = DiagramKey {
        source: source.clone(),
        palette: palette(cx),
    };
    if let Some(kept) = cx.default_global::<Drawings>().diagrams.entries.get(&key) {
        return (key, kept.clone());
    }
    keep_diagram(key.clone(), Diagram::Drawing, cx);
    let renderer = cx.svg_renderer();
    let (source, colors) = (source.clone(), key.palette.clone());
    let measurer = renderer.clone();
    let measure = move |text: &str, (family, size, weight, style): rich::Line| {
        let size = size as f32;
        let font = SvgTextFont {
            family,
            size,
            weight,
            style,
        };
        measurer.measure_text_width(text, &font).ok()
    };
    let work = draw_aside(
        move || {
            let drawn = rich::diagram(&source, &colors, measure)?;
            let tree = renderer
                .parse_svg(drawn.svg.as_bytes())
                .map_err(|error| error.to_string())?;
            Ok(Layout {
                tree,
                svg: drawn.svg,
                width: drawn.width,
                height: drawn.height,
            })
        },
        cx,
    );
    let made = key.clone();
    cx.spawn(async move |cx| {
        let diagram = match work.await {
            Ok(layout) => Diagram::Drawn {
                layout: Arc::new(layout),
                pictures: Vec::new(),
            },
            Err(error) => Diagram::Failed(error.into()),
        };
        cx.update(|cx| {
            keep_diagram(made, diagram, cx);
            cx.refresh_windows();
        });
    })
    .detach();
    (key, Diagram::Drawing)
}

fn keep_diagram(key: DiagramKey, diagram: Diagram, cx: &mut App) {
    let dropped = cx
        .default_global::<Drawings>()
        .diagrams
        .insert(key, diagram, KEPT_DIAGRAMS);
    for diagram in dropped {
        if let Diagram::Drawn { pictures, .. } = diagram {
            for image in pictures.into_iter().filter_map(|picture| picture.image) {
                cx.drop_image(image, None);
            }
        }
    }
}

/// The pictures of a diagram that is still kept.
fn pictures<'a>(key: &DiagramKey, cx: &'a mut App) -> Option<&'a mut Vec<Picture>> {
    let drawings = cx.default_global::<Drawings>();
    match drawings.diagrams.entries.get_mut(key)? {
        Diagram::Drawn { pictures, .. } => Some(pictures),
        _ => None,
    }
}

/// Rasterizes a diagram for `size` device pixels, one size at a time. Scaling a picture made at
/// another size breaks up its thin lines.
fn rasterize(key: &DiagramKey, layout: &Arc<Layout>, size: Size<DevicePixels>, cx: &mut App) {
    let width = size.width.0.max(0) as u32;
    let Some(kept) = pictures(key, cx) else {
        return;
    };
    let busy = kept
        .iter()
        .any(|picture| picture.width == width || picture.drawing);
    if busy || width == 0 {
        return;
    }
    kept.push(Picture {
        width,
        drawing: true,
        image: None,
    });
    let renderer = cx.svg_renderer();
    let layout = layout.clone();
    let draw = move || {
        renderer
            .render_parsed(&layout.tree, SvgSize::ExactSize(size))
            .map_err(|error| error.to_string())
    };
    let work = draw_aside(draw, cx);
    let key = key.clone();
    cx.spawn(async move |cx| {
        let image = work.await.ok();
        cx.update(|cx| {
            let Some(kept) = pictures(&key, cx) else {
                return;
            };
            // A size that cannot be drawn stays empty, so it is not tried again.
            let Some(picture) = kept.iter_mut().find(|picture| picture.width == width) else {
                return;
            };
            picture.drawing = false;
            picture.image = image;
            let old = (kept.len() > KEPT_PICTURES).then(|| kept.remove(0));
            if let Some(image) = old.and_then(|picture| picture.image) {
                cx.drop_image(image, None);
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Draws a diagram over the element's bounds, from the picture made for them or, until there is
/// one, the last.
fn diagram_picture(key: DiagramKey, layout: Arc<Layout>) -> impl IntoElement {
    let wanted = |bounds: Bounds<Pixels>, window: &Window| {
        bounds
            .size
            .map(|side| DevicePixels((f32::from(side) * window.scale_factor()).round() as i32))
    };
    let shown = key.clone();
    canvas(
        move |bounds, window, cx| rasterize(&key, &layout, wanted(bounds, window), cx),
        move |bounds, (), window, cx| {
            let width = wanted(bounds, window).width.0 as u32;
            let kept = pictures(&shown, cx)
                .map(|kept| &*kept)
                .into_iter()
                .flatten();
            let ready = kept.filter_map(|p| Some((p.width == width, p.image.clone()?)));
            if let Some((_, image)) = ready.max_by_key(|(exact, _)| *exact) {
                let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
            }
        },
    )
    .size_full()
}

fn source_box(source: &str, wrap: bool, cx: &App) -> Stateful<Div> {
    div()
        .id("source")
        .w_full()
        .font_family(super::rows::mono(cx))
        .text_size(rems(0.8125))
        .line_height(relative(1.55))
        .when(!wrap, |d| d.whitespace_nowrap().overflow_x_scroll())
        .child(SharedString::from(source.to_owned()))
}

struct Blocks {
    view: EntityId,
    links: Links,
    /// Diagrams and charts wait until the message is whole.
    streaming: bool,
}

impl Blocks {
    fn claim(&self, node: &mdast::Node, source: &str) -> Option<(Block, String, String)> {
        match node {
            mdast::Node::Paragraph(_) if outline::only_pictures(node) => {
                let pictures: Vec<_> = node
                    .children()?
                    .iter()
                    .filter_map(picture::Named::of)
                    .collect();
                let names: Vec<_> = pictures.iter().map(|named| named.alt.as_str()).collect();
                let names = names.join(" ");
                Some((Block::Pictures(pictures), names, source.to_owned()))
            }
            mdast::Node::Math(math) => {
                let raw = formula_source(&math.value, Some(source))?;
                let (tex, _) = math::delimited(&raw)?;
                let block = Block::Formula {
                    tex: tex.to_owned(),
                    raw: raw.clone(),
                };
                Some((block, raw.clone(), raw))
            }
            mdast::Node::Code(code) => {
                let lang = code.lang.as_deref().unwrap_or_default();
                if lang == VISUALIZATION {
                    let data: serde_json::Value = serde_json::from_str(&code.value).ok()?;
                    let path = data["path"].as_str()?.to_owned();
                    let title = data["title"]
                        .as_str()
                        .map(|title| title.trim().chars().take(200).collect::<String>())
                        .filter(|title| !title.is_empty());
                    let block = Block::Chart {
                        path: path.clone(),
                        title,
                        wide: data["mode"] == "wide",
                    };
                    return Some((block, path.clone(), path));
                }
                if !math::is_closed_fence(source) {
                    return None;
                }
                if math::is_math_lang(lang) && !code.value.trim().is_empty() {
                    let raw = source.trim_end().to_owned();
                    let block = Block::Formula {
                        tex: code.value.trim().to_owned(),
                        raw: raw.clone(),
                    };
                    return Some((block, raw.clone(), raw));
                }
                (lang.eq_ignore_ascii_case("mermaid")
                    && !self.streaming
                    && !code.value.trim().is_empty())
                .then(|| {
                    (
                        Block::Diagram(code.value.as_str().into()),
                        code.value.clone(),
                        source.to_owned(),
                    )
                })
            }
            _ => None,
        }
    }

    fn formula_block(
        &self,
        node: &MarkdownNode,
        raw: &str,
        tex: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let style = window.text_style();
        let size = f32::from(style.font_size.to_pixels(window.rem_size())) * MATH_SCALE;
        let id = node.source_range().map_or(0, |range| range.start);
        let selected = tint(self.view, node, cx);
        let numbered = math::numbered(tex).and_then(|(rest, label)| {
            let set = formula(&rest, true, size, style.color, window, cx).ok()?;
            let label = formula(&label, false, size, style.color, window, cx).ok()?;
            Some((set, Some(label)))
        });
        let made = match numbered {
            Some(made) => Ok(made),
            None => formula(tex, true, size, style.color, window, cx).map(|set| (set, None)),
        };
        let picture = |set: Set| {
            div()
                .flex_none()
                .w(px(set.width))
                .h(px(set.height))
                .child(img(ImageSource::Render(set.image)).size_full())
        };
        let content = match made {
            Ok((set, label)) => {
                let room = label
                    .as_ref()
                    .map(|label| px(label.width) + dp(12.).to_pixels(window.rem_size()));
                let mut row = div()
                    .id(("formula", id))
                    .flex_grow_1()
                    .max_w_full()
                    .when_some(room, |d, room| d.pl(room))
                    .flex()
                    .py(dp(4.))
                    .overflow_x_scroll()
                    // Auto margins centre it, and leave a wider one to start at the left.
                    .child(picture(set).mx_auto());
                // The wheel over a formula still scrolls the conversation.
                row.style().restrict_scroll_to_axis = Some(true);
                // A number stands at the right edge, on a line of its own when both do not fit.
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .child(row)
                    .when_some(label.zip(room), |d, (label, room)| {
                        d.child(
                            div()
                                .flex_none()
                                .w(room)
                                .flex()
                                .justify_end()
                                .child(picture(label)),
                        )
                    })
                    .into_any_element()
            }
            Err(error) => div()
                .flex()
                .flex_col()
                .gap(dp(4.))
                .px(dp(12.))
                .py(dp(8.))
                .rounded(dp(6.))
                .bg(theme::color(cx, "muted"))
                .child(source_box(raw, true, cx))
                .child(div().text_xs().text_color(cx.theme().danger).child(error))
                .into_any_element(),
        };
        div()
            .w_full()
            .when_some(selected, |d, color| d.bg(color))
            .on_mouse_down(MouseButton::Right, latex_menu(&self.links, tex))
            .child(content)
            .into_any_element()
    }

    fn diagram_block(&self, node: &MarkdownNode, code: &Arc<str>, cx: &mut App) -> AnyElement {
        let key = (
            self.view,
            node.source_range().map_or(0, |range| range.start),
        );
        let element_id = |part: &str| {
            ElementId::Name(format!("mermaid-{part}:{}:{}", key.0.as_u64(), key.1).into())
        };
        let shows_source = cx
            .try_global::<Drawings>()
            .is_some_and(|drawings| drawings.sources.contains(&key));
        let store = &self.links.model.read(cx).store;
        let toggle_label = store.tr(if shows_source {
            "mermaid.showDiagram"
        } else {
            "mermaid.showCode"
        });
        let expand = store.tr("image.expand");
        let failed = store.tr("mermaid.failed");
        let wrap = store.ui.code_wrap;
        // The header of a code block: no line under it.
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .pt(dp(6.))
            .pl(dp(12.))
            .pr(dp(6.))
            .text_size(dp(11.))
            .text_color(theme::color(cx, "foreground").opacity(0.72))
            .child(div().font_family(super::rows::mono(cx)).child("mermaid"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(dp(2.))
                    .child(
                        Button::new(element_id("toggle"))
                            .xsmall()
                            .ghost()
                            .icon(widgets::lucide(if shows_source {
                                "workflow"
                            } else {
                                "code"
                            }))
                            .tooltip(toggle_label)
                            .on_click(move |_, window, cx| {
                                let sources = &mut cx.default_global::<Drawings>().sources;
                                if !sources.remove(&key) {
                                    sources.insert(key);
                                }
                                window.refresh();
                            }),
                    )
                    .child(Clipboard::new(element_id("copy")).value(code.to_string())),
            );
        let body = if shows_source {
            set_waiting(key, false, cx);
            source_box(code, wrap, cx).p(dp(12.)).into_any_element()
        } else {
            let (diagram_key, diagram) = diagram(code, cx);
            set_waiting(key, matches!(diagram, Diagram::Drawing), cx);
            match diagram {
                // Nothing is shown of the source until the drawing is ready or has failed.
                Diagram::Drawing => div().h(dp(24.)).m(dp(12.)).into_any_element(),
                Diagram::Failed(error) => {
                    let error = if error.is_empty() {
                        SharedString::from(failed)
                    } else {
                        error
                    };
                    div()
                        .p(dp(12.))
                        .child(
                            div()
                                .mb(dp(8.))
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child(error),
                        )
                        .child(source_box(code, wrap, cx))
                        .into_any_element()
                }
                Diagram::Drawn { layout, .. } => {
                    let (width, height) = (layout.width, layout.height);
                    // As wide as drawn at most, scaled down to fit.
                    let mut frame = div().w_full().max_w(dp(width));
                    frame.style().aspect_ratio = Some(width / height);
                    let model = self.links.model.clone();
                    div()
                        .p(dp(12.))
                        .flex()
                        .justify_center()
                        .child(
                            frame
                                .id(element_id("open"))
                                .cursor_pointer()
                                .child(diagram_picture(diagram_key, layout.clone()))
                                .map(|d| widgets::with_tooltip(d, expand))
                                .on_click(move |_, _, cx| {
                                    let background = palette(cx).background;
                                    if let Ok(alone) =
                                        rich::sanitize(&layout.svg, Some(&background))
                                    {
                                        let picture = Image::from_bytes(
                                            ImageFormat::Svg,
                                            alone.svg.into_bytes(),
                                        );
                                        lightbox::show(
                                            &model,
                                            Arc::new(picture),
                                            Some("diagram.svg".into()),
                                            cx,
                                        );
                                    }
                                }),
                        )
                        .into_any_element()
                }
            }
        };
        div()
            .w_full()
            .rounded(dp(8.))
            .border_1()
            .border_color(if theme::is_dark(cx) {
                transparent_black()
            } else {
                theme::color(cx, "border").opacity(0.7)
            })
            .bg(theme::color(cx, "muted"))
            .overflow_hidden()
            .child(header)
            .child(
                div()
                    .bg(theme::color(cx, "background"))
                    .when_some(tint(self.view, node, cx), |d, color| d.bg(color))
                    .child(body),
            )
            .into_any_element()
    }
}

#[derive(Clone)]
struct FileLinkData {
    file: FileTarget,
    url: String,
    label: String,
}

fn plain_text(nodes: &[mdast::Node], out: &mut String) {
    for node in nodes {
        match node {
            mdast::Node::Text(text) => out.push_str(&text.value),
            mdast::Node::InlineCode(code) => out.push_str(&code.value),
            _ => {
                if let Some(children) = node.children() {
                    plain_text(children, out);
                }
            }
        }
    }
}

fn file_icon_name(path: &str) -> &'static str {
    if path.ends_with('/') || path.ends_with('\\') {
        return "folder-open";
    }
    let ext = path
        .rsplit('.')
        .next()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "mdx" | "csv" | "xls" | "xlsx"
        | "ppt" | "pptx" => "scroll-text",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" => "image",
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "rs" | "py" | "go" | "java" | "kt"
        | "c" | "cpp" | "h" | "hpp" | "cs" | "rb" | "php" | "sh" | "ps1" | "sql" | "json"
        | "yml" | "yaml" | "toml" | "xml" | "html" | "css" | "scss" => "code",
        _ => "file",
    }
}

struct FileLinks {
    view: EntityId,
    links: Links,
}

impl MarkdownPlugin for FileLinks {
    fn name(&self) -> &str {
        "verre-file-link"
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::Link(link) = node else {
            return None;
        };
        let LinkTarget::File(file) = self.links.target(&link.url) else {
            return None;
        };
        let mut label = String::new();
        plain_text(&link.children, &mut label);
        if label.trim().is_empty() {
            label = file.label();
        }
        let written = cx.node_source(node).unwrap_or_default().to_owned();
        Some(
            MarkdownNode::new(
                "verre-file-link",
                FileLinkData {
                    file,
                    url: link.url.clone(),
                    label: label.clone(),
                },
            )
            .text(label)
            .markdown(written),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        _: &InlineRenderContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let data = node.data::<FileLinkData>()?;
        let at = node.source_range().map_or(0, |range| range.start);
        let id = ElementId::Name(format!("file-chip:{}:{at}", self.view.as_u64()).into());
        let icon = file_icon_name(&data.file.path);
        let fg = theme::color(cx, "foreground");
        let muted = theme::color(cx, "mutedForeground");
        let border = theme::color(cx, "border").opacity(0.85);
        let bg = theme::color(cx, "muted").opacity(0.55);
        let hover_bg = theme::color(cx, "accent").opacity(0.85);
        let hover_border = theme::color(cx, "ring").opacity(0.45);
        let tip = data.file.label();
        let links_click = self.links.clone();
        let links_menu = self.links.clone();
        let file_click = data.file.clone();
        let file_menu = data.file.clone();
        let url_menu = data.url.clone();
        let chip = div()
            .id(id)
            .flex()
            .items_center()
            .gap(dp(5.))
            .max_w(dp(280.))
            .px(dp(6.))
            .py(dp(1.))
            .rounded(dp(6.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg).border_color(hover_border))
            .child(widgets::icon(icon, 12., muted))
            .child(div().min_w_0().truncate().child(SharedString::from(data.label.clone())))
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                links_menu.menu(
                    event.position,
                    LinkTarget::File(file_menu.clone()),
                    url_menu.clone(),
                    cx,
                );
            })
            .on_click(move |event, _, cx| {
                let held = event.modifiers();
                links_click.open_file(&file_click, held.control || held.platform, cx);
            })
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
        Some(InlineElement::new(div().flex().child(chip)))
    }
}

/// Adds formulas, diagrams and charts to the Markdown view drawing `view`.
pub fn extensions(
    base: MarkdownExtensions,
    view: EntityId,
    links: &Links,
    streaming: bool,
) -> MarkdownExtensions {
    base.plugin(InlineMath {
        view,
        links: links.clone(),
    })
    .plugin(ListMarks)
    .plugin(FileLinks {
        view,
        links: links.clone(),
    })
    .plugin(picture::InLine {
        view,
        links: links.clone(),
        streaming,
    })
    .plugin(Blocks {
        view,
        links: links.clone(),
        streaming,
    })
    // A message that stops streaming is parsed again, for the diagrams it now holds.
    .parser_revision(u64::from(streaming))
}

impl MarkdownPlugin for Blocks {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "verre-block"
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let (block, text, markdown) = self.claim(node, cx.node_source(node)?)?;
        Some(
            MarkdownNode::new("verre-block", block)
                .text(text)
                .markdown(markdown),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        match node.data::<Block>() {
            Some(Block::Formula { raw, tex }) => self.formula_block(node, raw, tex, window, cx),
            Some(Block::Diagram(code)) => self.diagram_block(node, code, cx),
            Some(Block::Chart { path, title, wide }) => {
                let key = (
                    self.view,
                    node.source_range().map_or(0, |range| range.start),
                );
                let visual = chart::Visual {
                    path,
                    title: title.as_deref(),
                    wide: *wide,
                };
                chart::block(&self.links, visual, key, self.streaming, window, cx)
            }
            Some(Block::Pictures(pictures)) => {
                let mut row = div().w_full().flex().flex_wrap().items_start().gap(dp(8.));
                let start = node.source_range().map_or(0, |range| range.start);
                for (index, named) in pictures.iter().enumerate() {
                    let place = picture::Place {
                        view: self.view,
                        links: &self.links,
                        streaming: self.streaming,
                        at: start + index,
                        // Several share a line, as they do in a browser.
                        in_line: pictures.len() > 1,
                    };
                    row = row.child(picture::picture(&place, named, window, cx));
                }
                row.when_some(tint(self.view, node, cx), |d, color| d.bg(color))
                    .into_any_element()
            }
            None => Empty.into_any_element(),
        }
    }
}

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
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use verre_client::{markdown::VISUALIZATION, math, outline};

use super::{
    chart, lightbox,
    markdown::Links,
    widgets::{self, dp},
};
use crate::{
    rich::{self, Palette},
    theme,
};

/// Formulas and diagrams kept drawn, as many formulas as the web app keeps.
const KEPT_FORMULAS: usize = 512;
const KEPT_DIAGRAMS: usize = 48;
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
        image: Arc<RenderImage>,
        svg: Arc<str>,
        width: f32,
        height: f32,
    },
    Failed(SharedString),
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct DiagramKey {
    source: Arc<str>,
    palette: Palette,
    zoom: u32,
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
}

impl Global for Drawings {}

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
    // Diagrams sit on the code block's surface.
    let surface = background.blend(Rgba::from(theme::color(cx, "muted")));
    let on = |role: &str| hex(theme::color(cx, role), surface);
    Palette {
        dark: theme::is_dark(cx),
        background: hex(surface.into(), background),
        card: on("card"),
        foreground: on("foreground"),
        muted: on("muted"),
        muted_foreground: on("mutedForeground"),
        border: on("border"),
        primary: on("primary"),
        destructive: hex(cx.theme().danger, surface),
    }
}

/// The diagram for `source`, starting it off the UI thread when it is new.
fn diagram(source: &Arc<str>, window: &mut Window, cx: &mut App) -> Diagram {
    let zoom = f32::from(window.rem_size()) / 16.;
    let key = DiagramKey {
        source: source.clone(),
        palette: palette(cx),
        zoom: (zoom * 100.).round() as u32,
    };
    if let Some(kept) = cx.default_global::<Drawings>().diagrams.entries.get(&key) {
        return kept.clone();
    }
    keep_diagram(key.clone(), Diagram::Drawing, cx);
    let renderer = cx.svg_renderer();
    let (source, colors) = (source.clone(), key.palette.clone());
    let work = cx.background_executor().spawn(async move {
        std::thread::Builder::new()
            .stack_size(DIAGRAM_STACK)
            .spawn(move || {
                let drawn = rich::diagram(&source, &colors)?;
                let image = renderer
                    .render_single_frame(drawn.svg.as_bytes(), zoom)
                    .map_err(|error| error.to_string())?;
                Ok::<_, String>((drawn, image))
            })
            .map_err(|error| error.to_string())?
            .join()
            .map_err(|_| String::new())?
    });
    cx.spawn(async move |cx| {
        let made = match work.await {
            Ok((drawn, image)) => Diagram::Drawn {
                image,
                svg: drawn.svg.into(),
                width: drawn.width,
                height: drawn.height,
            },
            Err(error) => Diagram::Failed(error.into()),
        };
        cx.update(|cx| {
            keep_diagram(key, made, cx);
            cx.refresh_windows();
        });
    })
    .detach();
    Diagram::Drawing
}

fn keep_diagram(key: DiagramKey, diagram: Diagram, cx: &mut App) {
    let dropped = cx
        .default_global::<Drawings>()
        .diagrams
        .insert(key, diagram, KEPT_DIAGRAMS);
    for diagram in dropped {
        if let Diagram::Drawn { image, .. } = diagram {
            cx.drop_image(image, None);
        }
    }
}

/// Source that stands where a drawing would.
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

    fn diagram_block(
        &self,
        node: &MarkdownNode,
        code: &Arc<str>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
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
            source_box(code, wrap, cx).p(dp(12.)).into_any_element()
        } else {
            match diagram(code, window, cx) {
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
                Diagram::Drawn {
                    image,
                    svg,
                    width,
                    height,
                } => {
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
                                .child(img(ImageSource::Render(image)).size_full())
                                .map(|d| widgets::with_tooltip(d, expand))
                                .on_click(move |_, _, cx| {
                                    let background = palette(cx).background;
                                    if let Ok(alone) = rich::sanitize(&svg, Some(&background)) {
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
            Some(Block::Diagram(code)) => self.diagram_block(node, code, window, cx),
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
            None => Empty.into_any_element(),
        }
    }
}

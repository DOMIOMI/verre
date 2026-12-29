//! Formulas and diagrams as SVG: RaTeX for TeX (KaTeX's fonts, drawn as outlines) and merman
//! for Mermaid. Diagram SVG is stripped of anything that could read a file or an address before
//! it is rasterized, shown large or saved.

use std::ops::Range;

use merman::{
    MermaidConfig, OperationControl, Renderer, SemanticParser,
    svg::{SvgPipeline, SvgRenderOptions},
};
use serde_json::json;

/// Longer TeX is shown as source, as in the web app.
const MAX_TEX: usize = 8192;
/// Room around a formula so no outline is clipped.
const PADDING: f64 = 1.;

pub struct Formula {
    pub svg: String,
    pub width: f32,
    pub height: f32,
    /// From the top to the baseline.
    pub baseline: f32,
}

/// RaTeX and merman can panic on unusual input. The packaged build unwinds, so such a source is
/// shown as text instead of taking the app down.
fn guarded<T>(draw: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(draw))
        .unwrap_or_else(|_| Err("The renderer failed on this source".into()))
}

/// `tex` at `size` pixels per em in `color`; the error says why it cannot be set.
pub fn formula(tex: &str, display: bool, size: f32, color: [f32; 4]) -> Result<Formula, String> {
    guarded(|| set_formula(tex, display, size, color))
}

fn set_formula(tex: &str, display: bool, size: f32, color: [f32; 4]) -> Result<Formula, String> {
    if tex.len() > MAX_TEX {
        return Err("Formula is too long".into());
    }
    let nodes = ratex_parser::parse(tex).map_err(|error| error.to_string())?;
    let style = if display {
        ratex_types::math_style::MathStyle::Display
    } else {
        ratex_types::math_style::MathStyle::Text
    };
    let [r, g, b, a] = color;
    let options = ratex_layout::LayoutOptions::default()
        .with_style(style)
        .with_color(ratex_types::color::Color::new(r, g, b, a));
    let list = ratex_layout::to_display_list(&ratex_layout::layout(&nodes, &options));
    let size = f64::from(size);
    let svg = ratex_svg::render_to_svg_with_color_syntax(
        &list,
        &ratex_svg::SvgOptions {
            font_size: size,
            padding: PADDING,
            stroke_width: size / 25.,
            embed_glyphs: true,
            ..Default::default()
        },
        ratex_svg::SvgColorSyntax::Rgb,
    );
    Ok(Formula {
        svg,
        width: (list.width * size + 2. * PADDING) as f32,
        height: ((list.height + list.depth) * size + 2. * PADDING) as f32,
        baseline: (list.height * size + PADDING) as f32,
    })
}

/// The theme colours a diagram is drawn in, as `#rrggbb`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Palette {
    pub dark: bool,
    pub background: String,
    pub card: String,
    pub foreground: String,
    pub muted: String,
    pub muted_foreground: String,
    pub border: String,
    pub primary: String,
    pub destructive: String,
}

/// Series colours of charts and diagrams, light then dark.
pub const SERIES: [[u32; 2]; 8] = [
    [0x155dfc, 0x51a2ff],
    [0xf54900, 0xff8904],
    [0x009966, 0x00d492],
    [0x9810fa, 0xc27aff],
    [0xe60076, 0xfb64b6],
    [0x0092b8, 0x00d3f2],
    [0xe17100, 0xffb900],
    [0x4f39f6, 0x7c86ff],
];

fn config(palette: &Palette) -> MermaidConfig {
    let p = palette;
    let series = |at: usize| format!("#{:06x}", SERIES[at % 8][usize::from(p.dark)]);
    let mut variables = json!({
        "darkMode": p.dark,
        "fontFamily": "\"Segoe UI\", \"PingFang SC\", \"Noto Sans\", sans-serif",
        "fontSize": "14px",
        "pieOpacity": "1",
        "quadrantPointFill": p.primary,
        "xyChart": {
            "backgroundColor": "transparent",
            "titleColor": p.foreground,
            "xAxisTitleColor": p.foreground,
            "yAxisTitleColor": p.foreground,
            "xAxisLabelColor": p.muted_foreground,
            "yAxisLabelColor": p.muted_foreground,
            "xAxisTickColor": p.border,
            "yAxisTickColor": p.border,
            "xAxisLineColor": p.border,
            "yAxisLineColor": p.border,
            "plotColorPalette": (0..8).map(series).collect::<Vec<_>>().join(","),
        },
    });
    // Each theme colour and the Mermaid variables drawn in it.
    let roles: [(&str, &str); 8] = [
        (
            &p.foreground,
            "primaryTextColor secondaryTextColor tertiaryTextColor textColor titleColor \
             actorTextColor signalTextColor labelTextColor loopTextColor noteTextColor \
             taskTextColor taskTextDarkColor taskTextLightColor taskTextOutsideColor \
             pieTitleTextColor pieLegendTextColor quadrantPointTextFill quadrantXAxisTextFill \
             quadrantYAxisTextFill quadrantTitleFill",
        ),
        (
            &p.background,
            "background edgeLabelBackground altSectionBkgColor pieSectionTextColor pieStrokeColor",
        ),
        (
            &p.card,
            "primaryColor mainBkg actorBkg labelBoxBkgColor taskBkgColor quadrant1Fill \
             quadrant3Fill",
        ),
        (
            &p.muted,
            "secondaryColor tertiaryColor clusterBkg noteBkgColor activationBkgColor \
             sectionBkgColor sectionBkgColor2 activeTaskBkgColor doneTaskBkgColor quadrant2Fill \
             quadrant4Fill",
        ),
        (
            &p.muted_foreground,
            "lineColor signalColor activationBorderColor taskBorderColor",
        ),
        (
            &p.border,
            "primaryBorderColor secondaryBorderColor tertiaryBorderColor nodeBorder clusterBorder \
             actorBorder actorLineColor labelBoxBorderColor noteBorderColor gridColor \
             doneTaskBorderColor pieOuterStrokeColor",
        ),
        (&p.primary, "activeTaskBorderColor"),
        (
            &p.destructive,
            "critBkgColor critBorderColor todayLineColor",
        ),
    ];
    for (color, names) in roles {
        for name in names.split_whitespace() {
            variables[name] = json!(color);
        }
    }
    for at in 0..12 {
        variables[format!("pie{}", at + 1)] = json!(series(at));
        variables[format!("cScale{at}")] = json!(series(at));
        variables[format!("cScaleLabel{at}")] = json!(p.background);
    }
    for at in 0..8 {
        variables[format!("git{at}")] = json!(series(at));
        variables[format!("gitBranchLabel{at}")] = json!(p.background);
    }
    MermaidConfig::from_value(json!({
        "theme": "base",
        "darkMode": p.dark,
        "htmlLabels": false,
        // Flat and compact, closer to how the web draws them.
        "look": "classic",
        "flowchart": { "htmlLabels": false, "padding": 10, "nodeSpacing": 40, "rankSpacing": 40 },
        "sequence": {
            "width": 80, "height": 44, "actorMargin": 40, "messageMargin": 32, "boxMargin": 8,
            "noteMargin": 8, "diagramMarginX": 8, "diagramMarginY": 8, "actorFontSize": 14,
            "noteFontSize": 13, "messageFontSize": 13,
        },
        "securityLevel": "strict",
        // The diagram follows the app, not its own directives.
        "secure": [
            "secure", "securityLevel", "startOnLoad", "maxTextSize", "maxEdges",
            "suppressErrorRendering", "theme", "themeVariables", "themeCSS", "fontFamily",
            "darkMode", "htmlLabels",
        ],
        "themeVariables": variables,
    }))
}

/// A sanitized diagram, its size in CSS pixels.
#[derive(Debug, Clone)]
pub struct Diagram {
    pub svg: String,
    pub width: f32,
    pub height: f32,
}

/// Lays out Mermaid `source`; the error is shown above the source.
pub fn diagram(source: &str, palette: &Palette) -> Result<Diagram, String> {
    guarded(|| lay_out(source, palette))
}

fn lay_out(source: &str, palette: &Palette) -> Result<Diagram, String> {
    let parser = SemanticParser::new().with_site_config(config(palette));
    let renderer = Renderer::new().with_semantic_parser(parser);
    let request = renderer
        .default_svg_request()
        .with_pipeline(SvgPipeline::resvg_safe())
        .with_options(SvgRenderOptions {
            diagram_id: Some("verre".into()),
            ..Default::default()
        });
    let output = renderer
        .render_svg_with(source, request, OperationControl::new())
        .map_err(|error| error.to_string())?;
    // Label boxes are opaque, or edges run through the text, and lifelines a hairline.
    // merman refuses `themeCSS`.
    let svg = output
        .svg()
        .replace(HALF_LABEL, ".edgeLabel rect{opacity:1;")
        .replace("</style>", THIN_LINES);
    sanitize(&svg, None)
}

/// Mermaid draws sequence lifelines twice as heavy as the other borders.
const THIN_LINES: &str = "#verre line{stroke-width:1px;}</style>";

/// Mermaid's edge label boxes, half transparent.
const HALF_LABEL: &str = ".edgeLabel rect{opacity:0.5;";

/// Elements that draw or run something from outside the document.
const FORBIDDEN: [&str; 10] = [
    "script",
    "image",
    "img",
    "foreignObject",
    "iframe",
    "object",
    "embed",
    "audio",
    "video",
    "feImage",
];

/// CSS with no way to name anything outside the document.
fn inert_css(css: &str) -> String {
    // Escapes could spell the names looked for.
    let css = css.replace('\\', "");
    let lower = css.to_ascii_lowercase();
    let mut out = String::with_capacity(css.len());
    let mut from = 0;
    while from < css.len() {
        let rest = &lower[from..];
        let url = rest.find("url(");
        let import = rest.find("@import");
        let Some(at) = url.into_iter().chain(import).min() else {
            break;
        };
        out.push_str(&css[from..from + at]);
        from += at;
        if import == Some(at) {
            out.push_str("@-");
            from += "@import".len();
        } else {
            let target = lower[from + 4..].trim_start_matches([' ', '"', '\'']);
            out.push_str(if target.starts_with('#') {
                "url("
            } else {
                "none("
            });
            from += 4;
        }
    }
    out.push_str(&css[from..]);
    out
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `svg` without scripts, pictures, links or anything naming an outside resource. With a
/// `background` it stands alone: its own size and that colour behind it.
pub fn sanitize(svg: &str, background: Option<&str>) -> Result<Diagram, String> {
    let document = roxmltree::Document::parse(svg).map_err(|error| error.to_string())?;
    let root = document.root_element();
    if root.tag_name().name() != "svg" {
        return Err("Not an SVG document".into());
    }
    let view_box: Vec<f32> = root
        .attribute("viewBox")
        .unwrap_or_default()
        .split([' ', ','])
        .filter_map(|part| part.parse().ok())
        .collect();
    let [x, y, width, height] = view_box[..] else {
        return Err("The diagram has no size".into());
    };
    if !(width > 0. && height > 0.) {
        return Err("The diagram is empty".into());
    }
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut skipped = 0..0;
    for node in document.descendants() {
        let range = node.range();
        if range.start < skipped.end {
            continue;
        }
        if node.is_pi() {
            edits.push((range, String::new()));
            continue;
        }
        if node.is_text() {
            let styled = node
                .parent()
                .is_some_and(|parent| parent.tag_name().name() == "style");
            if styled {
                let css = node.text().unwrap_or_default();
                edits.push((range, escape(&inert_css(css))));
            }
            continue;
        }
        if !node.is_element() {
            continue;
        }
        let name = node.tag_name().name();
        if FORBIDDEN.iter().any(|bad| name.eq_ignore_ascii_case(bad)) {
            edits.push((range.clone(), String::new()));
            skipped = range;
            continue;
        }
        for attribute in node.attributes() {
            let name = attribute.name().to_ascii_lowercase();
            let value = attribute.value();
            let outside = match name.as_str() {
                "href" => !value.starts_with('#'),
                "src" | "srcset" | "base" => true,
                _ if name.starts_with("on") => true,
                _ => inert_css(value) != value,
            };
            if outside {
                edits.push((attribute.range(), String::new()));
            }
        }
    }
    if let Some(background) = background {
        for attribute in root.attributes() {
            if matches!(attribute.name(), "width" | "height" | "style") {
                edits.push((attribute.range(), String::new()));
            }
        }
        // Just after `<svg`, and just after the root's opening tag.
        let name_end = root.range().start + "<svg".len();
        edits.push((
            name_end..name_end,
            format!(" width=\"{width}\" height=\"{height}\""),
        ));
        let open = opening_end(svg, root.range().start).ok_or("Unclosed SVG tag")?;
        edits.push((
            open..open,
            format!(
                "<rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" fill=\"{}\"/>",
                escape(background)
            ),
        ));
    }
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    let mut out = String::with_capacity(svg.len());
    let mut from = 0;
    for (range, with) in edits {
        if range.start < from {
            continue;
        }
        out.push_str(&svg[from..range.start]);
        out.push_str(&with);
        from = range.end;
    }
    out.push_str(&svg[from..]);
    Ok(Diagram {
        svg: out,
        width,
        height,
    })
}

/// The byte after the `>` closing the tag that opens at `start`.
fn opening_end(svg: &str, start: usize) -> Option<usize> {
    let mut quote = None;
    for (at, byte) in svg.bytes().enumerate().skip(start) {
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b'>' => return Some(at + 1),
            None => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> Palette {
        let grey = |v: u8| format!("#{v:02x}{v:02x}{v:02x}");
        Palette {
            dark: true,
            background: grey(10),
            card: grey(20),
            foreground: grey(240),
            muted: grey(40),
            muted_foreground: grey(150),
            border: grey(60),
            primary: "#3355ff".into(),
            destructive: "#ff3333".into(),
        }
    }

    #[test]
    fn edge_labels_hide_the_line_behind_them() {
        let svg = diagram("flowchart LR\n  A -->|no| B", &palette())
            .unwrap()
            .svg;
        assert!(svg.contains(".edgeLabel rect{opacity:1;"), "{svg}");
        assert!(!svg.contains(HALF_LABEL));
    }
    #[test]
    fn a_panicking_renderer_becomes_an_error() {
        let drawn: Result<(), String> = guarded(|| panic!("bad input"));
        assert!(drawn.is_err());
    }

    #[test]
    fn removes_everything_that_reaches_outside() {
        let svg = r##"<?xml-stylesheet href="https://e/x.css"?><svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 10 20" width="100%" style="max-width: 10px;" onload="x()"><style>@import url(https://e/a.css); a{fill:url("//e/b")} b{fill:u\72l(c)} c{marker:url(#m)}</style><a xlink:href="https://e"><text>hi</text></a><image href="C:/secret.png"/><foreignObject><img src="x"/></foreignObject><use href="#m"/><use href="file.svg#m"/><path fill="url(https://e/p)" d="M0 0"/><script>alert(1)</script></svg>"##;
        let out = sanitize(svg, None).unwrap();
        for gone in [
            "url(https",
            "url(&quot;//",
            "href=\"https",
            "xml-stylesheet",
            "secret",
            "<image",
            "foreignObject",
            "script",
            "onload",
            "@import",
            "file.svg",
            "\\",
        ] {
            assert!(!out.svg.contains(gone), "{gone} in {}", out.svg);
        }
        for kept in ["hi", "url(#m)", "href=\"#m\"", "max-width: 10px"] {
            assert!(out.svg.contains(kept), "{kept} not in {}", out.svg);
        }
        assert_eq!((out.width, out.height), (10., 20.));
        let alone = sanitize(&out.svg, Some("#000000")).unwrap().svg;
        assert!(alone.contains("width=\"10\" height=\"20\""));
        assert!(alone.contains("fill=\"#000000\"/>") && !alone.contains("max-width"));
        roxmltree::Document::parse(&alone).unwrap();
    }

    #[test]
    fn draws_each_diagram_type_without_outside_references() {
        for source in [
            "flowchart LR\n A[开始] -->|yes| B{Choose}\n click A \"https://evil.example\"\n C@{ img: \"https://evil.example/i.png\" }",
            "sequenceDiagram\n Alice->>Bob: Hi",
            "classDiagram\n Animal <|-- Duck",
            "stateDiagram-v2\n [*] --> Still",
            "erDiagram\n A ||--o{ B : has",
            "gantt\n dateFormat YYYY-MM-DD\n Task :a1, 2026-01-01, 3d",
            "pie\n \"a\" : 1",
            "mindmap\n root((r))\n  a",
            "gitGraph\n commit",
            "%%{init: {\"themeCSS\": \"@import url(https://evil.example/a.css);\"}}%%\nflowchart TD\n A-->B",
        ] {
            let drawn = diagram(source, &palette()).unwrap_or_else(|e| panic!("{source}: {e}"));
            assert!(
                !drawn.svg.contains("evil.example"),
                "{source}: {}",
                drawn.svg
            );
            assert!(!drawn.svg.contains("<image") && !drawn.svg.contains("<foreignObject"));
        }
        assert!(diagram("flowchart TD\n A -->", &palette()).is_err());
        assert!(diagram("not a diagram", &palette()).is_err());
    }

    #[test]
    fn sets_formulas_and_refuses_bad_tex() {
        let set = formula(r"\frac{a}{b} + \color{red}{x}", true, 20., [1., 1., 1., 1.]).unwrap();
        assert!(set.width > 20. && set.baseline > 0. && set.baseline < set.height);
        assert!(!set.svg.contains("<text"));
        assert!(formula(r"\frac{", true, 20., [0.; 4]).is_err());
        assert!(formula(&"{".repeat(5000), false, 20., [0.; 4]).is_err());
        assert!(formula(&"x".repeat(MAX_TEX + 1), false, 20., [0.; 4]).is_err());
    }
}

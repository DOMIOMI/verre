//! The charts of a `visualize` file (`visualizationChart.ts`, `ChartFigure.tsx`,
//! `Visualization.tsx`): which paths may be previewed, the JSON blocks read from the HTML, and
//! where each mark goes. The HTML is scanned as text; nothing in it runs.

use serde_json::Value;

/// `path` relative to `cwd` when it names a file that may be previewed.
pub fn relative_html(cwd: &str, path: &str) -> Option<String> {
    let drive = |text: &str| {
        let bytes = text.as_bytes();
        bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/'
    };
    let windows = drive(&cwd.replace('\\', "/"));
    if !windows && (!cwd.starts_with('/') || cwd.starts_with("//")) {
        return None;
    }
    let file = if windows {
        path.replace('\\', "/")
    } else {
        path.to_owned()
    };
    let absolute = if windows {
        drive(&file)
    } else {
        file.starts_with('/')
    };
    let relative = if absolute {
        let root = if windows {
            cwd.replace('\\', "/")
        } else {
            cwd.to_owned()
        };
        let root = format!("{}/", root.trim_end_matches('/'));
        let head = file.get(..root.len())?;
        let inside = if windows {
            head.to_lowercase() == root.to_lowercase()
        } else {
            head == root
        };
        if !inside {
            return None;
        }
        &file[root.len()..]
    } else {
        if file.starts_with('/') || file.starts_with('~') {
            return None;
        }
        let mut rest = file.as_str();
        while let Some(next) = rest.strip_prefix("./") {
            rest = next.trim_start_matches('/');
        }
        rest
    };
    let bad = |part: &str| matches!(part, "" | "." | "..") || part.eq_ignore_ascii_case(".git");
    (!relative.is_empty() && !relative.contains(['\\', ':']) && !relative.split('/').any(bad))
        .then(|| relative.to_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Line,
    Bar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NumberFormat {
    pub percent: bool,
    pub minimum: usize,
    pub maximum: usize,
}

impl NumberFormat {
    /// `value` as `Intl.NumberFormat` writes it for the common locales.
    pub fn format(&self, value: f64, locale: &str) -> String {
        let language = locale.split(['-', '_']).next().unwrap_or_default();
        let (group, decimal) = match language {
            "de" | "es" | "pt" | "it" | "nl" | "id" | "da" | "tr" => (".", ','),
            "fr" => ("\u{202f}", ','),
            "ru" | "pl" | "cs" | "sv" | "fi" | "nb" | "uk" => ("\u{a0}", ','),
            _ => (",", '.'),
        };
        let value = if self.percent { value * 100. } else { value };
        let (whole, mut fraction) = rounded(value.abs(), self.maximum);
        while fraction.len() > self.minimum && fraction.ends_with('0') {
            fraction.pop();
        }
        let mut out = String::new();
        if value < 0. && (whole != "0" || fraction.bytes().any(|b| b != b'0')) {
            out.push('-');
        }
        // Spanish leaves four-digit numbers together.
        let grouped = language != "es" || whole.len() > 4;
        for (at, digit) in whole.chars().enumerate() {
            if grouped && at > 0 && (whole.len() - at) % 3 == 0 {
                out.push_str(group);
            }
            out.push(digit);
        }
        if !fraction.is_empty() {
            out.push(decimal);
            out.push_str(&fraction);
        }
        if self.percent {
            match language {
                "de" | "es" | "ru" => out.push('\u{a0}'),
                "fr" => out.push('\u{202f}'),
                _ => {}
            }
            out.push('%');
        }
        out
    }
}

/// The digits of `value` with `places` after the point. The shortest decimal form is rounded,
/// halves up, as the browser rounds it: 1.005 gives 1.01.
fn rounded(value: f64, places: usize) -> (String, String) {
    let text = value.to_string();
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut digits: Vec<u8> = whole.bytes().chain(fraction.bytes()).collect();
    let keep = whole.len() + places;
    let up = digits.get(keep).is_some_and(|&digit| digit >= b'5');
    digits.resize(keep, b'0');
    let mut point = whole.len();
    if up {
        match digits.iter().rposition(|&digit| digit != b'9') {
            Some(at) => {
                digits[at] += 1;
                digits[at + 1..].fill(b'0');
            }
            None => {
                digits.fill(b'0');
                digits.insert(0, b'1');
                point += 1;
            }
        }
    }
    let text: String = digits.into_iter().map(char::from).collect();
    (text[..point].to_owned(), text[point..].to_owned())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub values: Vec<Option<f64>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    pub title: String,
    pub description: String,
    pub kind: Kind,
    pub axis: String,
    pub labels: Vec<String>,
    pub series: Vec<Series>,
    pub min: f64,
    pub max: f64,
    pub format: NumberFormat,
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(value)) => value.as_f64() != Some(0.),
        Some(Value::String(value)) => !value.is_empty(),
        Some(_) => true,
    }
}

fn label(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => number.as_f64().map(|n| n.to_string()),
        _ => None,
    }
}

fn unique(values: &[Value]) -> bool {
    values
        .iter()
        .enumerate()
        .all(|(at, value)| !values[..at].contains(value))
}

fn number_format(spec: &Value) -> NumberFormat {
    let format = &spec["valueFormat"];
    let digits = |value: &Value| {
        value
            .as_f64()
            .filter(|v| v.fract() == 0. && (0. ..=10.).contains(v))
            .map(|v| v as usize)
    };
    let minimum = digits(&format["minimumFractionDigits"]).unwrap_or(0);
    let maximum = digits(&format["maximumFractionDigits"])
        .or_else(|| digits(&spec["valueDecimals"]))
        .unwrap_or(2)
        .max(minimum);
    NumberFormat {
        percent: format["style"] == "percent",
        minimum,
        maximum,
    }
}

fn chart(data: &Value) -> Option<Chart> {
    let spec = data.get("spec").filter(|spec| spec.is_object())?;
    let rows = data.get("rows")?.as_array()?;
    let kind = match spec["type"].as_str()? {
        "line" => Kind::Line,
        "bar" => Kind::Bar,
        _ => return None,
    };
    let axis = spec["x"].as_str()?;
    if truthy(spec.get("series")) || truthy(spec.get("stacked")) {
        return None;
    }
    let names = match &spec["y"] {
        Value::Array(names) => names.clone(),
        name => vec![name.clone()],
    };
    if names.is_empty() || names.len() > 8 || rows.is_empty() || rows.len() > 500 || !unique(&names)
    {
        return None;
    }
    let columns = match data.get("columns") {
        None => None,
        Some(columns) => {
            let columns = columns.as_array()?;
            if columns.len() > 128 || !unique(columns) {
                return None;
            }
            Some(columns)
        }
    };
    let column = |name: &str| -> Vec<Option<&Value>> {
        match columns {
            Some(columns) => {
                let index = columns.iter().position(|column| column == name);
                rows.iter().map(|row| row.as_array()?.get(index?)).collect()
            }
            None => rows.iter().map(|row| row.as_object()?.get(name)).collect(),
        }
    };
    let labels = column(axis)
        .into_iter()
        .map(|value| value.and_then(label))
        .collect::<Option<Vec<_>>>()?;
    let mut series = Vec::new();
    for name in &names {
        let name = name.as_str()?;
        let values = column(name)
            .into_iter()
            .map(|value| match value? {
                Value::Null => Some(None),
                value => value.as_f64().filter(|v| v.is_finite()).map(Some),
            })
            .collect::<Option<Vec<_>>>()?;
        series.push(Series {
            name: name.to_owned(),
            values,
        });
    }
    let points = || {
        series
            .iter()
            .flat_map(|s| s.values.iter().flatten().copied())
    };
    points().next()?;
    let mut min = points().fold(f64::INFINITY, f64::min);
    let mut max = points().fold(f64::NEG_INFINITY, f64::max);
    if kind == Kind::Bar || spec["startAtZero"] != Value::Bool(false) {
        (min, max) = (min.min(0.), max.max(0.));
    }
    let bound = |at: usize| spec["yDomain"].get(at).and_then(Value::as_f64);
    match (bound(0), bound(1)) {
        (Some(low), Some(high)) if low <= min && high >= max => (min, max) = (low, high),
        _ => {}
    }
    if min == max {
        let margin = match min.abs() * 0.1 {
            0. => 1.,
            margin => margin,
        };
        (min, max) = (min - margin, max + margin);
    }
    if !(max - min).is_finite() || max <= min {
        return None;
    }
    let title = data["title"].as_str().map(str::to_owned);
    Some(Chart {
        title: title.unwrap_or_else(|| {
            series
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(" · ")
        }),
        description: data["description"].as_str().unwrap_or_default().to_owned(),
        kind,
        axis: axis.to_owned(),
        labels,
        series,
        min,
        max,
        format: number_format(spec),
    })
}

/// Elements whose content is text, so tags inside them are not elements.
const RAW_TEXT: [&str; 8] = [
    "script", "style", "textarea", "title", "xmp", "iframe", "noembed", "noframes",
];

/// The contents of the `<script type="application/json" data-viz-chart>` blocks of `html`.
fn chart_blocks(html: &str) -> Vec<&str> {
    // Only ASCII is folded, so offsets match.
    let lower = html.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut blocks = Vec::new();
    let mut templates = 0usize;
    let mut at = 0;
    while let Some(found) = lower[at..].find('<') {
        at += found + 1;
        if lower[at..].starts_with("!--") {
            at = lower[at + 3..]
                .find("-->")
                .map_or(lower.len(), |end| at + 3 + end + 3);
            continue;
        }
        let closing = bytes.get(at) == Some(&b'/');
        let start = at + usize::from(closing);
        if !bytes.get(start).is_some_and(u8::is_ascii_alphabetic) {
            continue;
        }
        let mut end = start;
        let space = |b: u8| b.is_ascii_whitespace() || b == b'/';
        while end < bytes.len() && !space(bytes[end]) && bytes[end] != b'>' {
            end += 1;
        }
        let name = &lower[start..end];
        let (mut json, mut chart) = (false, false);
        // Attributes, so a `>` inside a quoted value does not end the tag.
        loop {
            while end < bytes.len() && space(bytes[end]) {
                end += 1;
            }
            if end >= bytes.len() || bytes[end] == b'>' {
                break;
            }
            let from = end;
            end += 1;
            while end < bytes.len() && !space(bytes[end]) && !matches!(bytes[end], b'>' | b'=') {
                end += 1;
            }
            let attribute = &lower[from..end];
            while end < bytes.len() && bytes[end].is_ascii_whitespace() {
                end += 1;
            }
            let mut value = "";
            if bytes.get(end) == Some(&b'=') {
                end += 1;
                while end < bytes.len() && bytes[end].is_ascii_whitespace() {
                    end += 1;
                }
                let quote = bytes
                    .get(end)
                    .copied()
                    .filter(|b| matches!(b, b'"' | b'\''));
                let from = end + usize::from(quote.is_some());
                end = from;
                while end < bytes.len()
                    && match quote {
                        Some(quote) => bytes[end] != quote,
                        None => !bytes[end].is_ascii_whitespace() && bytes[end] != b'>',
                    }
                {
                    end += 1;
                }
                value = &lower[from..end];
                end = (end + usize::from(quote.is_some())).min(bytes.len());
            }
            json |= attribute == "type" && value == "application/json";
            chart |= attribute == "data-viz-chart";
        }
        at = (end + 1).min(lower.len());
        if name == "template" {
            templates = if closing {
                templates.saturating_sub(1)
            } else {
                templates + 1
            };
        }
        if closing || !RAW_TEXT.contains(&name) {
            continue;
        }
        let close = format!("</{name}");
        let mut from = at;
        let content_end = loop {
            let Some(found) = lower[from..].find(&close) else {
                break lower.len();
            };
            let found = from + found;
            match bytes.get(found + close.len()) {
                Some(&b) if !space(b) && b != b'>' => from = found + 1,
                _ => break found,
            }
        };
        if name == "script" && json && chart && templates == 0 {
            blocks.push(&html[at..content_end]);
        }
        at = content_end;
    }
    blocks
}

/// One to eight charts, or none when any block or chart is not one this draws.
pub fn read_charts(html: &str) -> Option<Vec<Chart>> {
    let blocks = chart_blocks(html);
    if blocks.is_empty() || blocks.len() > 8 {
        return None;
    }
    let mut charts = Vec::new();
    for block in blocks {
        let data: Value = serde_json::from_str(block).ok()?;
        let entries = match data.get("charts").and_then(Value::as_array) {
            Some(entries) => entries.iter().collect(),
            None => vec![&data],
        };
        if entries.len() + charts.len() > 8 {
            return None;
        }
        for entry in entries {
            charts.push(chart(entry)?);
        }
    }
    (!charts.is_empty()).then_some(charts)
}

/// Top of the plot inside the drawing.
pub const PLOT_TOP: f32 = 12.;
/// Height of the drawing below the plot, for the x labels.
pub const PLOT_EXTRA: f32 = 42.;

/// Where a chart's marks go at one width, in design pixels.
#[derive(Debug, Clone, Copy)]
pub struct Geometry {
    pub height: f32,
    pub left: f32,
    pub span: f32,
    pub step: f32,
    start: f32,
    count: usize,
    min: f64,
    max: f64,
}

impl Geometry {
    /// `tick_chars` is the length of the longest y tick label.
    pub fn new(chart: &Chart, width: f32, tick_chars: usize) -> Self {
        let count = chart.labels.len();
        let banded = chart.kind == Kind::Bar || count == 1;
        let left = (width * 0.32).min(12. + tick_chars as f32 * 7.);
        let span = (width - left - 10.).max(1.);
        let step = span / (if banded { count } else { count - 1 }) as f32;
        Self {
            height: if width < 400. { 162. } else { 196. },
            left,
            span,
            step,
            start: left + if banded { step / 2. } else { 0. },
            count,
            min: chart.min,
            max: chart.max,
        }
    }

    pub fn ticks(chart: &Chart) -> [f64; 5] {
        std::array::from_fn(|at| chart.min + (chart.max - chart.min) * (at as f64 / 4.))
    }

    pub fn x(&self, index: usize) -> f32 {
        self.start + index as f32 * self.step
    }

    pub fn y(&self, value: f64) -> f32 {
        PLOT_TOP + self.height * (1. - ((value - self.min) / (self.max - self.min)) as f32)
    }

    /// The index nearest the horizontal offset `x`.
    pub fn pick(&self, x: f32) -> usize {
        (((x - self.start) / self.step).round().max(0.) as usize).min(self.count - 1)
    }

    /// The indexes whose x labels are drawn.
    pub fn labelled(&self) -> Vec<usize> {
        let room = ((self.span / 65.).floor() as usize).max(1);
        let stride = (self.count - 1).div_ceil(room).max(1);
        (0..self.count)
            .filter(|&at| {
                at == 0
                    || at == self.count - 1
                    || at % stride == 0 && (self.count - 1 - at) as f32 * self.step >= 50.
            })
            .collect()
    }
}

/// An x label cut to ten characters.
pub fn short_label(label: &str) -> String {
    if label.chars().count() <= 10 {
        return label.to_owned();
    }
    let head: String = label.chars().take(9).collect();
    format!("{head}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(json: &str) -> String {
        format!("<p>x</p><script data-viz-chart type=\"Application/JSON\">{json}</script>")
    }

    const LINE: &str =
        r#"{"spec":{"type":"line","x":"m","y":"v"},"rows":[{"m":"a","v":2},{"m":2024,"v":null}]}"#;

    #[test]
    fn keeps_previews_inside_the_workspace() {
        let cwd = r"D:\work\app";
        for (path, expected) in [
            ("out/a.html", Some("out/a.html")),
            (r".\out\a.html", Some("out/a.html")),
            ("d:/WORK/app/a.html", Some("a.html")),
            ("D:/work/other/a.html", None),
            ("../a.html", None),
            ("a/.GIT/b.html", None),
            ("~/a.html", None),
            ("//host/a.html", None),
            ("C:a.html", None),
        ] {
            assert_eq!(relative_html(cwd, path).as_deref(), expected, "{path}");
        }
        assert_eq!(relative_html("/w", "/w/a.html").as_deref(), Some("a.html"));
        assert_eq!(relative_html("/w", "/W/a.html"), None);
        assert_eq!(relative_html("//server/w", "a.html"), None);
        assert_eq!(relative_html("relative", "a.html"), None);
    }

    #[test]
    fn reads_only_the_chart_blocks() {
        let charts = read_charts(&block(LINE)).unwrap();
        assert_eq!(charts[0].title, "v");
        assert_eq!(charts[0].labels, ["a", "2024"]);
        assert_eq!(charts[0].series[0].values, [Some(2.), None]);
        assert_eq!((charts[0].min, charts[0].max), (0., 2.));
        let hidden = format!(
            "<!-- {0} --><template>{0}</template><style>{0}</style><script>var a='{0}'</script><div title='>{1}'>",
            block(LINE),
            "<script data-viz-chart type=application/json>{}"
        );
        assert_eq!(read_charts(&hidden), None);
        assert_eq!(
            read_charts("<script type=application/json>{}</script>"),
            None
        );
    }

    #[test]
    fn one_bad_chart_rejects_all() {
        let bad = r#"{"spec":{"type":"pie","x":"m","y":"v"},"rows":[{}]}"#;
        assert_eq!(read_charts(&(block(LINE) + &block(bad))), None);
        for json in [
            r#"{"spec":{"type":"bar","x":"m","y":"v","stacked":true},"rows":[{"m":"a","v":1}]}"#,
            r#"{"spec":{"type":"bar","x":"m","y":["v","v"]},"rows":[{"m":"a","v":1}]}"#,
            r#"{"spec":{"type":"bar","x":"m","y":"v"},"rows":[{"m":"a","v":null}]}"#,
            r#"{"spec":{"type":"bar","x":"m","y":"v"},"rows":[{"m":"a","v":"1"}]}"#,
            "not json",
        ] {
            assert_eq!(read_charts(&block(json)), None, "{json}");
        }
        let nine = format!(r#"{{"charts":[{}]}}"#, [LINE; 9].join(","));
        assert_eq!(read_charts(&block(&nine)), None);
    }

    #[test]
    fn widens_domains_and_formats_numbers() {
        let flat = r#"{"columns":["m","v"],"spec":{"type":"line","x":"m","y":"v","startAtZero":false,"yDomain":[6,7],"valueFormat":{"style":"percent","maximumFractionDigits":1}},"rows":[["a",5]]}"#;
        let chart = &read_charts(&block(flat)).unwrap()[0];
        assert_eq!((chart.min, chart.max), (4.5, 5.5));
        assert_eq!(chart.format.format(0.12345, "en-US"), "12.3%");
        let plain = NumberFormat {
            percent: false,
            minimum: 0,
            maximum: 2,
        };
        assert_eq!(plain.format(-1234567.005, "en"), "-1,234,567.01");
        assert_eq!(plain.format(1234.5, "de-DE"), "1.234,5");
        assert_eq!(plain.format(-0.001, "zh-CN"), "0");
    }

    #[test]
    fn thins_labels_and_picks_the_nearest_point() {
        let rows = (0..40)
            .map(|n| format!(r#"{{"m":{n},"v":{n}}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let json = format!(r#"{{"spec":{{"type":"line","x":"m","y":"v"}},"rows":[{rows}]}}"#);
        let chart = &read_charts(&block(&json)).unwrap()[0];
        let geometry = Geometry::new(chart, 600., 2);
        let labelled = geometry.labelled();
        assert_eq!((labelled[0], *labelled.last().unwrap()), (0, 39));
        assert!(labelled.len() <= 10);
        assert!(labelled[..labelled.len() - 1]
            .iter()
            .skip(1)
            .all(|&at| geometry.x(39) - geometry.x(at) >= 50.));
        assert_eq!(geometry.pick(-5.), 0);
        assert_eq!(geometry.pick(geometry.x(7) + 1.), 7);
        assert_eq!(geometry.pick(5000.), 39);
        assert_eq!(short_label("September 2026"), "September…");
    }
}

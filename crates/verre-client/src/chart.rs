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

/// The short units of a language, largest first: from which value, divided by what, and written
/// how (CLDR's short forms, as the browser writes them). Languages without a translation of the
/// app get the English ones.
fn units(locale: &str) -> &'static [(f64, f64, &'static str)] {
    let mut parts = locale.split(['-', '_']);
    match parts.next().unwrap_or_default() {
        "zh" if parts.any(|part| matches!(part, "Hant" | "TW" | "HK" | "MO")) => {
            &[(1e12, 1e12, "兆"), (1e8, 1e8, "億"), (1e4, 1e4, "萬")]
        }
        "zh" => &[(1e12, 1e12, "万亿"), (1e8, 1e8, "亿"), (1e4, 1e4, "万")],
        "ja" => &[(1e12, 1e12, "兆"), (1e8, 1e8, "億"), (1e4, 1e4, "万")],
        "ko" => &[
            (1e12, 1e12, "조"),
            (1e8, 1e8, "억"),
            (1e4, 1e4, "만"),
            (1e3, 1e3, "천"),
        ],
        "es" => &[
            (1e12, 1e12, "\u{a0}B"),
            (1e10, 1e9, "\u{a0}mil\u{a0}M"),
            (1e6, 1e6, "\u{a0}M"),
            (1e3, 1e3, "\u{a0}mil"),
        ],
        "de" => &[
            (1e12, 1e12, "\u{a0}Bio."),
            (1e9, 1e9, "\u{a0}Mrd."),
            (1e6, 1e6, "\u{a0}Mio."),
        ],
        "fr" => &[
            (1e12, 1e12, "\u{a0}Bn"),
            (1e9, 1e9, "\u{a0}Md"),
            (1e6, 1e6, "\u{a0}M"),
            (1e3, 1e3, "\u{a0}k"),
        ],
        _ => &[
            (1e12, 1e12, "T"),
            (1e9, 1e9, "B"),
            (1e6, 1e6, "M"),
            (1e3, 1e3, "K"),
        ],
    }
}

/// `value` in the short unit it reaches: 1.5M, 150万.
fn compact(value: f64, locale: &str) -> String {
    let unit = units(locale)
        .iter()
        .find(|(from, ..)| value.abs() >= *from * (1. - 1e-9));
    let (by, name) = unit.map_or((1., ""), |&(_, by, name)| (by, name));
    let plain = NumberFormat {
        percent: false,
        minimum: 0,
        maximum: 3,
    };
    format!("{}{name}", plain.format(value / by, locale))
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
    /// The values a line is drawn at, evenly apart.
    pub ticks: Vec<f64>,
    pub format: NumberFormat,
}

impl Chart {
    /// What stands beside each tick: only the digits that tell them apart, and large numbers in
    /// short units. The values themselves are read out in full elsewhere.
    pub fn tick_labels(&self, locale: &str) -> Vec<String> {
        let step = self.ticks[1] - self.ticks[0];
        let largest = self
            .ticks
            .iter()
            .fold(0f64, |top, tick| top.max(tick.abs()));
        if !self.format.percent && largest >= 1e4 && step >= largest / 100. {
            return self
                .ticks
                .iter()
                .map(|&tick| compact(tick, locale))
                .collect();
        }
        let shown = step * if self.format.percent { 100. } else { 1. };
        let digits = (-shown.log10() - 1e-9).ceil().clamp(0., 12.) as usize;
        let format = NumberFormat {
            minimum: digits,
            maximum: digits,
            ..self.format
        };
        self.ticks
            .iter()
            .map(|&tick| format.format(tick, locale))
            .collect()
    }

    /// Whether values lie on both sides of zero, so its line is the one to read from.
    pub fn crosses_zero(&self) -> bool {
        self.min < 0. && self.max > 0.
    }
}

/// Ticks 1, 2 or 5 times a power of ten apart, three to seven of them, and the domain they
/// span. A domain the chart `named` stays as it is, and a chart of `whole` numbers has no tick
/// between two of them.
fn scale(min: f64, max: f64, named: bool, whole: bool) -> (f64, f64, Vec<f64>) {
    let raw = (max - min) / 4.;
    let power = 10f64.powf(raw.log10().floor());
    let lead = raw / power;
    let mut step = power
        * match lead {
            _ if lead < 1.5 => 1.,
            _ if lead < 3. => 2.,
            _ if lead < 7. => 5.,
            _ => 10.,
        };
    if whole {
        step = step.max(1.);
    }
    let (low, high) = (min / step, max / step);
    let (first, last) = if named {
        ((low - 1e-9).ceil(), (high + 1e-9).floor())
    } else {
        ((low + 1e-9).floor(), (high - 1e-9).ceil())
    };
    let count = last - first;
    let (bottom, top) = (first * step, last * step);
    if !(1. ..=10.).contains(&count) || !(top - bottom).is_finite() || top <= bottom {
        return (min, max, vec![min, max]);
    }
    let ticks = (0..=count as usize)
        .map(|at| (first + at as f64) * step)
        .collect();
    if named {
        (min, max, ticks)
    } else {
        (bottom, top, ticks)
    }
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

/// Enough places to tell the ticks of a range apart, for a chart that names none.
fn places(min: f64, max: f64, percent: bool) -> usize {
    let step = (max - min) / 4. * if percent { 100. } else { 1. };
    ((-step.log10()).ceil() + 1.).clamp(2., 12.) as usize
}

fn number_format(spec: &Value, min: f64, max: f64) -> NumberFormat {
    let format = &spec["valueFormat"];
    let digits = |value: &Value| {
        value
            .as_f64()
            .filter(|v| v.fract() == 0. && (0. ..=10.).contains(v))
            .map(|v| v as usize)
    };
    let percent = format["style"] == "percent";
    let minimum = digits(&format["minimumFractionDigits"]).unwrap_or(0);
    let maximum = digits(&format["maximumFractionDigits"])
        .or_else(|| digits(&spec["valueDecimals"]))
        .unwrap_or_else(|| places(min, max, percent))
        .max(minimum);
    NumberFormat {
        percent,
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
    let named = match (bound(0), bound(1)) {
        (Some(low), Some(high)) if low <= min && high >= max => {
            (min, max) = (low, high);
            true
        }
        _ => false,
    };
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
    let format = number_format(spec, min, max);
    let whole = !format.percent && points().all(|value| value.fract() == 0.);
    let (min, max, ticks) = scale(min, max, named, whole);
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
        ticks,
        format,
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

/// About how wide the longest tick label is drawn.
pub fn tick_width(labels: &[String]) -> f32 {
    let wide = |c: char| if c > '\u{2fff}' { 11. } else { 7. };
    let widths = labels.iter().map(|label| label.chars().map(wide).sum());
    widths.fold(0., f32::max)
}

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
    pub fn new(chart: &Chart, width: f32, tick_width: f32) -> Self {
        let count = chart.labels.len();
        let banded = chart.kind == Kind::Bar || count == 1;
        let left = (width * 0.32).min(12. + tick_width);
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

    /// The x labels that fit beside each other: the first and last always, the rest at even
    /// steps wherever they touch neither.
    pub fn labels(&self, labels: &[String], measure: impl Fn(&str) -> f32) -> Vec<Label> {
        let (left, right) = (self.left, self.left + self.span);
        let room = (self.step - LABEL_GAP).clamp(LABEL_MIN, LABEL_MAX);
        let place = |at: usize| {
            let mut text = labels[at].clone();
            let mut width = measure(&text);
            if width > room {
                let ends: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
                let cut = |count: usize| format!("{}…", text[..ends[count]].trim_end());
                let (mut low, mut high) = (0, ends.len() - 1);
                while low < high {
                    let middle = (low + high).div_ceil(2);
                    if measure(&cut(middle)) <= room {
                        low = middle;
                    } else {
                        high = middle - 1;
                    }
                }
                text = cut(low);
                width = measure(&text);
            }
            let x = (self.x(at) - width / 2.).min(right - width).max(left);
            Label { text, x, width }
        };
        let last = self.count - 1;
        let mut shown = vec![place(0)];
        let clear = |before: &Label, after: &Label| before.x + before.width + LABEL_GAP <= after.x;
        if last == 0 {
            return shown;
        }
        let end = place(last);
        if !clear(&shown[0], &end) {
            return shown;
        }
        let placed: Vec<Label> = (1..last).map(place).collect();
        let widest = placed
            .iter()
            .chain([&shown[0], &end])
            .map(|label| label.width)
            .fold(0., f32::max);
        let stride = (((widest + LABEL_GAP) / self.step).ceil() as usize).max(1);
        for label in placed.into_iter().skip(stride - 1).step_by(stride) {
            if clear(&shown[shown.len() - 1], &label) && clear(&label, &end) {
                shown.push(label);
            }
        }
        shown.push(end);
        shown
    }
}

/// The narrowest and widest an x label is cut to, and the space between two.
const LABEL_MIN: f32 = 72.;
const LABEL_MAX: f32 = 140.;
const LABEL_GAP: f32 = 8.;

/// An x label as drawn, from its left edge.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub text: String,
    pub x: f32,
    pub width: f32,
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
        assert_eq!(chart.tick_labels("en")[0], "440%");
        assert!((chart.max - 5.6).abs() < 1e-9);
        assert_eq!(chart.format.format(0.12345, "en-US"), "12.3%");
        let small = r#"{"spec":{"type":"line","x":"m","y":"v"},"rows":[{"m":"a","v":0.0011},{"m":"b","v":0.0049}]}"#;
        let chart = &read_charts(&block(small)).unwrap()[0];
        assert_eq!(
            chart.tick_labels("en"),
            ["0.000", "0.001", "0.002", "0.003", "0.004", "0.005"]
        );
        assert_eq!(chart.format.format(0.0049, "en"), "0.0049");
        let plain = NumberFormat {
            percent: false,
            minimum: 0,
            maximum: 2,
        };
        assert_eq!(plain.format(-1234567.005, "en"), "-1,234,567.01");
        assert_eq!(plain.format(1234.5, "de-DE"), "1.234,5");
        assert_eq!(plain.format(-0.001, "zh-CN"), "0");
    }

    /// The cases `visualizationChart.test.ts` reads too.
    #[test]
    fn places_ticks_at_round_values() {
        let cases: Vec<Value> = serde_json::from_str(include_str!(
            "../../../apps/web/src/components/chat/ticks.cases.json"
        ))
        .unwrap();
        for case in cases {
            let rows: Vec<Value> = case["values"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(at, value)| serde_json::json!({ "m": at, "v": value }))
                .collect();
            let mut spec = case["spec"].clone();
            spec["x"] = "m".into();
            spec["y"] = "v".into();
            let data = serde_json::json!({ "spec": spec, "rows": rows }).to_string();
            let chart = &read_charts(&block(&data)).unwrap()[0];
            for (locale, labels) in case["ticks"].as_object().unwrap() {
                let labels: Vec<&str> = labels
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|label| label.as_str().unwrap())
                    .collect();
                assert_eq!(
                    chart.tick_labels(locale),
                    labels,
                    "{} in {locale}",
                    case["name"]
                );
            }
        }
    }

    #[test]
    fn thins_labels_and_picks_the_nearest_point() {
        let rows = (0..40)
            .map(|n| format!(r#"{{"m":{n},"v":{n}}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let json = format!(r#"{{"spec":{{"type":"line","x":"m","y":"v"}},"rows":[{rows}]}}"#);
        let chart = &read_charts(&block(&json)).unwrap()[0];
        let geometry = Geometry::new(chart, 600., 14.);
        assert_eq!(geometry.pick(-5.), 0);
        assert_eq!(geometry.pick(geometry.x(7) + 1.), 7);
        assert_eq!(geometry.pick(5000.), 39);
        // Dates, then long names, in type about 6px to a letter and 11px to an ideograph.
        let measure = |text: &str| {
            text.chars()
                .map(|c| if c.is_ascii() { 6. } else { 11. })
                .sum::<f32>()
        };
        for (names, width) in [
            (vec!["2026-01-01".to_owned(); 40], 600.),
            (vec!["2026-01-01".to_owned(); 40], 360.),
            (vec!["\u{5317}\u{4eac}".repeat(5); 40], 600.),
        ] {
            let labels = Geometry::new(chart, width, 14.).labels(&names, measure);
            assert!(labels.len() > 2);
            assert!(labels
                .windows(2)
                .all(|pair| pair[0].x + pair[0].width + 8. <= pair[1].x));
            let end = labels.last().unwrap();
            assert!(labels[0].x >= 0. && end.x + end.width <= width);
        }
    }
}

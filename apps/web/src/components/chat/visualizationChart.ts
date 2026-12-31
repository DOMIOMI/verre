export type Chart = {
  title: string;
  description: string;
  type: "line" | "bar";
  axis: string;
  labels: string[];
  series: { name: string; values: (number | null)[] }[];
  min: number;
  max: number;
  /** The values a line is drawn at, evenly apart. */
  ticks: number[];
  format: Intl.NumberFormat;
};

function record(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value);
}

function finite(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

/** Enough places to tell the ticks of a range apart, for a chart that names none. */
function places(min: number, max: number, percent: boolean) {
  const step = ((max - min) / 4) * (percent ? 100 : 1);
  return Math.min(12, Math.max(2, Math.ceil(-Math.log10(step)) + 1));
}

function numberFormat(spec: Record<string, unknown>, min: number, max: number) {
  const format = record(spec.valueFormat) ? spec.valueFormat : {};
  const digits = (value: unknown) => finite(value) && Number.isInteger(value) && value >= 0 && value <= 10 ? value : undefined;
  const minimum = digits(format.minimumFractionDigits) ?? 0;
  const percent = format.style === "percent";
  const maximum = Math.max(minimum, digits(format.maximumFractionDigits) ?? digits(spec.valueDecimals) ?? places(min, max, percent));
  return new Intl.NumberFormat(undefined, {
    style: percent ? "percent" : "decimal",
    minimumFractionDigits: minimum,
    maximumFractionDigits: maximum,
  });
}

/** Ticks 1, 2 or 5 times a power of ten apart, three to seven of them, and the domain they span. A
 * domain the chart `named` stays as it is, and a chart of `whole` numbers has no tick between two of them. */
function scale(min: number, max: number, named: boolean, whole: boolean) {
  const raw = (max - min) / 4;
  const power = 10 ** Math.floor(Math.log10(raw));
  const lead = raw / power;
  let step = power * (lead < 1.5 ? 1 : lead < 3 ? 2 : lead < 7 ? 5 : 10);
  if (whole) step = Math.max(1, step);
  const first = named ? Math.ceil(min / step - 1e-9) : Math.floor(min / step + 1e-9);
  const last = named ? Math.floor(max / step + 1e-9) : Math.ceil(max / step - 1e-9);
  const count = last - first;
  const [bottom, top] = [first * step, last * step];
  if (!(count >= 1 && count <= 10) || !Number.isFinite(top - bottom) || top <= bottom) return { min, max, ticks: [min, max] };
  const ticks = Array.from({ length: count + 1 }, (_, at) => (first + at) * step + 0);
  return named ? { min, max, ticks } : { min: bottom, max: top, ticks };
}

/** What stands beside each tick: only the digits that tell them apart, and large numbers in short
 * units. The values themselves are read out in full elsewhere. */
export function tickLabels({ ticks, format }: Pick<Chart, "ticks" | "format">, locale?: string) {
  const percent = format.resolvedOptions().style === "percent";
  const step = ticks[1]! - ticks[0]!;
  const largest = Math.max(...ticks.map(Math.abs));
  const digits = Math.min(12, Math.max(0, Math.ceil(-Math.log10(step * (percent ? 100 : 1)) - 1e-9)));
  const short = !percent && largest >= 1e4 && step >= largest / 100;
  const written = new Intl.NumberFormat(locale, short
    ? { notation: "compact", maximumFractionDigits: 3 }
    : { style: percent ? "percent" : "decimal", minimumFractionDigits: digits, maximumFractionDigits: digits });
  return ticks.map((value) => written.format(value));
}

/** About how wide the longest tick label is drawn. */
export function tickWidth(labels: string[]) {
  return Math.max(...labels.map((label) => [...label].reduce((sum, c) => sum + (c > "\u2fff" ? 11 : 7), 0)));
}

export function readChart(data: unknown): Chart | null {
  if (!record(data) || !record(data.spec) || !Array.isArray(data.rows)) return null;
  const { spec, rows, columns } = data;
  const { type, x: axis, y: measures, yDomain } = spec;
  if ((type !== "line" && type !== "bar") || typeof axis !== "string" || spec.series || spec.stacked) return null;
  const names: unknown[] = Array.isArray(measures) ? measures : [measures];
  if (!names.length || names.length > 8 || !rows.length || rows.length > 500 || new Set(names).size !== names.length) return null;
  if (columns !== undefined && (!Array.isArray(columns) || columns.length > 128 || new Set(columns).size !== columns.length)) return null;
  const column = (name: string) => {
    if (Array.isArray(columns)) {
      const index = columns.indexOf(name);
      return rows.map((row) => Array.isArray(row) && index >= 0 ? row[index] as unknown : undefined);
    }
    return rows.map((row) => record(row) && Object.hasOwn(row, name) ? row[name] : undefined);
  };
  const labels = column(axis);
  if (!labels.every((value) => typeof value === "string" || finite(value))) return null;
  const series: Chart["series"] = [];
  for (const name of names) {
    if (typeof name !== "string") return null;
    const values = column(name);
    if (!values.every((value): value is number | null => value === null || finite(value))) return null;
    series.push({ name, values });
  }
  const points = series.flatMap(({ values }) => values.filter(finite));
  if (!points.length) return null;
  let min = Math.min(...points);
  let max = Math.max(...points);
  if (type === "bar" || spec.startAtZero !== false) {
    min = Math.min(0, min);
    max = Math.max(0, max);
  }
  let named = false;
  if (Array.isArray(yDomain) && finite(yDomain[0]) && finite(yDomain[1]) && yDomain[0] <= min && yDomain[1] >= max) {
    [min, max] = [yDomain[0], yDomain[1]];
    named = true;
  }
  if (min === max) {
    const margin = Math.abs(min) * 0.1 || 1;
    min -= margin;
    max += margin;
  }
  if (!Number.isFinite(max - min) || max <= min) return null;
  const format = numberFormat(spec, min, max);
  const whole = format.resolvedOptions().style !== "percent" && points.every(Number.isInteger);
  return {
    title: typeof data.title === "string" ? data.title : names.join(" · "),
    description: typeof data.description === "string" ? data.description : "",
    type, axis, labels: labels.map(String), series, ...scale(min, max, named, whole), format,
  };
}

/** The narrowest and widest an x label is cut to, and the space between two. */
const LABEL_MIN = 72;
const LABEL_MAX = 140;
const LABEL_GAP = 8;

/** The x labels that fit beside each other: the first and last always, the rest at even steps
 * wherever they touch neither. `x` places a point; labels stay between `left` and `right`. */
export function axisLabels(
  labels: string[],
  x: (index: number) => number,
  left: number,
  right: number,
  measure: (text: string) => number,
) {
  const last = labels.length - 1;
  const step = last ? x(1) - x(0) : right - left;
  const room = Math.max(LABEL_MIN, Math.min(LABEL_MAX, step - LABEL_GAP));
  const place = (index: number) => {
    let text = labels[index]!;
    let width = measure(text);
    if (width > room) {
      const chars = [...text];
      let [low, high] = [0, chars.length - 1];
      while (low < high) {
        const middle = Math.ceil((low + high) / 2);
        if (measure(`${chars.slice(0, middle).join("")}…`) <= room) low = middle;
        else high = middle - 1;
      }
      text = `${chars.slice(0, low).join("").trimEnd()}…`;
      width = measure(text);
    }
    return { index, text, width, x: Math.max(left, Math.min(right - width, x(index) - width / 2)) };
  };
  const shown = [place(0)];
  if (!last) return shown;
  const end = place(last);
  if (end.x < shown[0]!.x + shown[0]!.width + LABEL_GAP) return shown;
  const placed = Array.from({ length: last - 1 }, (_, at) => place(at + 1));
  const widest = Math.max(shown[0]!.width, end.width, ...placed.map((label) => label.width));
  const stride = Math.max(1, Math.ceil((widest + LABEL_GAP) / step));
  for (let at = stride; at < last; at += stride) {
    const label = placed[at - 1]!;
    const before = shown.at(-1)!;
    if (label.x >= before.x + before.width + LABEL_GAP && label.x + label.width + LABEL_GAP <= end.x) shown.push(label);
  }
  return [...shown, end];
}

export function readCharts(html: string): Chart[] | null {
  const template = document.createElement("template");
  template.innerHTML = html;
  const blocks = template.content.querySelectorAll('script[type="application/json" i][data-viz-chart]');
  if (!blocks.length || blocks.length > 8) return null;
  const charts: Chart[] = [];
  for (const block of blocks) {
    let data: unknown;
    try {
      data = JSON.parse(block.textContent ?? "");
    } catch {
      return null;
    }
    const entries = record(data) && Array.isArray(data.charts) ? data.charts : [data];
    if (entries.length + charts.length > 8) return null;
    for (const entry of entries) {
      const parsed = readChart(entry);
      if (!parsed) return null;
      charts.push(parsed);
    }
  }
  return charts.length ? charts : null;
}

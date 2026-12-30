import { copyText } from "./utils";

export type TableCopyFormat = "markdown" | "csv" | "html";

const KEPT_TAGS = new Set(["STRONG", "EM", "DEL", "CODE", "SUB", "SUP", "KBD"]);

function escapeHtml(text: string) {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

/** What a cell shows, without the page's own controls: as text, or with its formatting. */
function cell(node: Node, html: boolean): string {
  const inside = () => [...node.childNodes].map((child) => cell(child, html)).join("");
  if (node.nodeType === Node.TEXT_NODE) {
    const text = (node.nodeValue ?? "").replace(/\s+/g, " ");
    return html ? escapeHtml(text) : text;
  }
  if (!(node instanceof Element) || node.classList.contains("chat-math-render")) return "";
  if (node.tagName === "BR") return html ? "<br>" : "\n";
  const href = node.tagName === "A" ? node.getAttribute("href") : null;
  if (href && !href.startsWith("#")) {
    const text = inside();
    if (html) return `<a href="${escapeHtml(href)}">${text}</a>`;
    return text === href ? text : `${text} (${href})`;
  }
  const tag = node.tagName.toLowerCase();
  return html && KEPT_TAGS.has(node.tagName) ? `<${tag}>${inside()}</${tag}>` : inside();
}

function rows(table: HTMLTableElement) {
  return [...table.querySelectorAll("tr")].map((row) => [...row.querySelectorAll("th, td")]);
}

function serializeTableToCsv(table: HTMLTableElement): string {
  const numeric = /^[+-]?(?:\d+\.?\d*|\.\d+)$/;
  // Spreadsheets run a cell starting like a formula.
  const neutralize = (value: string) => (/^[=+\-@\t\r]/.test(value) && !numeric.test(value) ? `'${value}` : value);
  const escape = (raw: string) => {
    const value = neutralize(raw);
    return /[",\r\n]/.test(value) ? `"${value.replace(/"/g, '""')}"` : value;
  };
  const text = (node: Element) => cell(node, false).replace(/ *\n */g, "\n").trim();
  return rows(table).map((row) => row.map((node) => escape(text(node))).join(",")).join("\r\n");
}

function serializeTableToHtml(table: HTMLTableElement): string {
  const row = (cells: Element[]) => {
    const align = (node: Element) => (node as HTMLElement).style.textAlign;
    const open = (node: Element) => `${node.tagName.toLowerCase()}${align(node) ? ` style="text-align:${align(node)}"` : ""}`;
    return `<tr>${cells.map((node) => `<${open(node)}>${[...node.childNodes].map((child) => cell(child, true)).join("").trim()}</${node.tagName.toLowerCase()}>`).join("")}</tr>`;
  };
  const [head, ...body] = rows(table);
  return `<table>${head ? `<thead>${row(head)}</thead>` : ""}${body.length ? `<tbody>${body.map(row).join("")}</tbody>` : ""}</table>`;
}

/** `source` is the table as it was written. */
export async function copyTable(table: HTMLTableElement, source: string, format: TableCopyFormat): Promise<boolean> {
  if (format === "markdown") return copyText(source);
  if (format === "csv") return copyText(serializeTableToCsv(table));
  const html = serializeTableToHtml(table);
  if (typeof ClipboardItem !== "undefined" && navigator.clipboard?.write) {
    try {
      await navigator.clipboard.write([
        new ClipboardItem({
          "text/html": new Blob([`<meta charset="utf-8">${html}`], { type: "text/html" }),
          "text/plain": new Blob([source], { type: "text/plain" }),
        }),
      ]);
      return true;
    } catch {
      // Fall through to plain text HTML copy.
    }
  }
  return copyText(html);
}

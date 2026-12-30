/** Mirrors `crates/verre-proto/src/excerpt.rs`. */
export const PREVIEW = 160;

export function cutPreview(text: string) {
  const flat = [...text.split(/\s+/).filter(Boolean).join(" ")];
  return flat.length > PREVIEW ? `${flat.slice(0, PREVIEW).join("")}…` : flat.join("");
}

function words(line: string) {
  return line
    .replace(/!?\[([^[\]]*)\]\([^)\s]*\)/g, "$1")
    .replace(/\*\*|~~|`/g, "")
    .replace(/(^|[^\p{L}\p{N}])[*_]+(?=\S)/gu, "$1")
    .replace(/(?<=\S)[*_]+(?=$|[^\p{L}\p{N}])/gu, "");
}

function bare(line: string): { text: string; heading: boolean } {
  let text = line.trim();
  for (;;) {
    const heading = /^#{1,6}\s+(.*)$/.exec(text);
    if (heading) return { text: heading[1]!, heading: true };
    const next = text.replace(/^(?:>(?: |$)|[-*+] |\[[ xX]\] |\d+[.)] )/, "").trimStart();
    if (next === text) return { text, heading: false };
    text = next;
  }
}

const isRule = (line: string) => line.length > 2 && /^[|\-: *_=]+$/.test(line);
const isRow = (line: string) => (line.length > 1 && line.startsWith("|")) || line.split(" | ").length > 2;

function plain(text: string) {
  const lines = text.slice(0, PREVIEW * 4).split("\n").flatMap((line) => {
    if (/^\s*(?:```|~~~)/.test(line) || isRule(line.trim())) return [];
    const { text } = bare(line);
    return isRow(text) ? text.split("|").map((cell) => words(cell.trim())).filter(Boolean).join(" · ") : words(text);
  });
  return lines.filter(Boolean).join(" ");
}

/** The start of an answer's prose. Headings stand in for an answer without any, and what is left
 * of code and tables for one without either. */
export function replyPreview(text: string) {
  const prose: string[] = [];
  const headings: string[] = [];
  let length = 0;
  let fence: string | null = null;
  for (const line of text.split("\n")) {
    const mark = /^\s*(```|~~~)/.exec(line)?.[1];
    if (mark && (fence === null || fence === mark)) {
      fence = fence === null ? mark : null;
      continue;
    }
    const { text: content, heading } = bare(line);
    if (fence !== null || !content || isRule(content) || isRow(content)) continue;
    (heading ? headings : prose).push(words(content));
    if (!heading) length += content.length;
    if (length > PREVIEW * 4) break;
  }
  return cutPreview(prose.join(" ")) || cutPreview(headings.join(" ")) || cutPreview(plain(text));
}

// The HTML agents and READMEs write among Markdown, turned into Markdown of the same meaning
// (`crates/verre-client/src/html.rs`). What is not listed here stays text, so a reply about a tag
// still shows it.

import { marked } from "marked";

const ENTITIES: Record<string, string> = { "&lt;": "<", "&gt;": ">", "&quot;": '"', "&#39;": "'", "&apos;": "'", "&amp;": "&" };
const decode = (text: string) => text.replace(/&(?:lt|gt|quot|#39|apos|amp);/g, (entity) => ENTITIES[entity]!);
const escapeLabel = (text: string) => text.replace(/[[\]\\$]/g, "\\$&");
/** Without the tags in it, on one line. */
const words = (html: string) => html.replace(/<\/?[a-z][^<>\n]*>/gi, "").split(/\s+/).filter(Boolean).join(" ");

function attribute(attributes: string, name: string) {
  const match = new RegExp(`(?:^|\\s)${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)')`, "i").exec(attributes);
  return match ? decode(match[1] ?? match[2] ?? "") : undefined;
}

function address(value: string | undefined) {
  const url = value?.trim();
  return url && !/[<>\n]/.test(url) ? url : undefined;
}

/** Code, which is left alone: fenced, also on the line of a list item, then in a line. */
const CODE = /^(?:[ \t>]|[-*+][ \t]|\d{1,9}[.)][ \t])*(`{3,}|~{3,})[^\n]*\n(?:[\s\S]*?^[ \t>]*\1[`~]*[ \t]*$|[\s\S]*)|(?<!`)(`+)(?!`)(?:(?!\n\n)[\s\S])*?(?<!`)\2(?!`)/;
const COMMON = /<img\b([^<>\n]*)>|<a\b([^<>\n]*)>((?:(?!\n\n|<\/a>)[\s\S])*)<\/a>|<details(?:\s+open(?:="[^"]*")?)?\s*>(?=\s*<summary)|<\/details>(?=[ \t]*$)|<summary\b[^<>\n]*>((?:(?!\n\n|<\/summary>)[\s\S])*)<\/summary>/;
const LAYOUT = /<!--[\s\S]*?-->|<h([1-6])\b[^<>\n]*>((?:(?!\n\n|<\/h\d>)[\s\S])*)<\/h\d>|<\/?(p|div|center)\b[^<>\n]*>|<\/?(?:picture|source|span)\b[^<>\n]*>/;
const IN_REPLY = new RegExp(`${CODE.source}|${COMMON.source}`, "gim");
const IN_DOCUMENT = new RegExp(`${CODE.source}|${COMMON.source}|${LAYOUT.source}`, "gim");

export function htmlAsMarkdown(text: string, document = false): string {
  if (!(document ? /<[!/a-z]/i : /<(?:img|a|details|summary)\b/i).test(text)) return text;
  if (!/^(?: {4}| {0,3}\t)/m.test(text)) return convert(text, document);
  // Only a parse tells code set in by its indent from the text of a list.
  let out = "";
  let pending = "";
  for (const token of marked.lexer(text)) {
    if (token.type === "code" && token.codeBlockStyle === "indented") {
      out += convert(pending, document) + token.raw;
      pending = "";
    } else pending += token.raw;
  }
  return out + convert(pending, document);
}

function convert(text: string, document: boolean): string {
  return text.replace(document ? IN_DOCUMENT : IN_REPLY, (whole: string, ...groups: (string | undefined)[]) => {
    const [fence, ticks, img, link, label, summary, level, heading, wrapper] = groups;
    if (fence || ticks) return whole;
    if (img !== undefined) {
      const source = address(attribute(img, "src"));
      return source ? `![${escapeLabel(attribute(img, "alt") ?? "")}](<${source}>)` : whole;
    }
    if (link !== undefined) {
      const href = address(attribute(link, "href"));
      if (!href || label === undefined) return whole;
      const picture = /^\s*<img\b([^<>\n]*)>/i.exec(label);
      return `[${escapeLabel(picture ? attribute(picture[1]!, "alt") || href : words(label))}](<${href}>)`;
    }
    if (summary !== undefined) return `\n\n**${words(summary)}**\n\n`;
    if (/^<\/?details/i.test(whole)) return "\n\n";
    if (heading !== undefined) return `\n\n${"#".repeat(Number(level))} ${heading.trim().startsWith("<") ? convert(heading.trim(), true) : words(heading)}\n\n`;
    return wrapper ? "\n\n" : "";
  });
}

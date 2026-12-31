/**
 * Markdown that is still being written: the marks left open at its end are closed or left out, so
 * a link or bold words look from the start as they will once finished. The native app has the same
 * rules in `crates/verre-client/src/unfinished.rs`; both are checked against the same cases.
 */

/** Past this a `[` is taken for a plain bracket. */
const LONGEST_LABEL = 200;

/** Marks opened at the end of `text` and not closed yet: closed when they already hold something, left out when they do not. A link shows its label until its address is whole. */
export function completeMarkdown(text: string) {
  const start = lastInline(text);
  if (start === null) return text;
  const tail = finish(Array.from(text.slice(start)));
  return tail === null ? text : text.slice(0, start) + tail;
}

const isSpace = (char: string | undefined) => char !== undefined && /\s/.test(char);

const leadingSpace = (line: string) => /^[ \t]*/.exec(line)![0].length;

/** The length of what stands before the words of a line: spaces, quote marks, a list marker and heading marks. */
function markerLength(line: string) {
  return /^[ \t]*(?:(?:>|[-+*](?=[ \t])|#+(?=[ \t])|\d{1,9}[.)](?=[ \t]))[ \t]*)*/.exec(line)![0].length;
}

/** Where the inline text of the last block begins; null inside a code block. */
function lastInline(text: string) {
  let fence: { mark: string; length: number; quoted: boolean } | null = null;
  let indentedCode = false;
  let start = 0;
  let fresh = true;
  let at = 0;
  for (const line of text.match(/[^\n]*\n|[^\n]+$/g) ?? []) {
    const begin = at;
    at += line.length;
    if (fence) {
      const quote = /^(?:[ \t]*>)*/.exec(line)![0].length;
      if (!fence.quoted || quote) {
        const body = line.slice(fence.quoted ? quote : 0).trim();
        if (body.length >= fence.length && body.split("").every((char) => char === fence!.mark)) {
          fence = null;
          fresh = true;
          start = at;
        }
        continue;
      }
      // A code block in a quote ends with the quote.
      fence = null;
      fresh = true;
    }
    if (!line.trim()) {
      fresh = true;
      indentedCode = false;
      start = at;
      continue;
    }
    const marker = markerLength(line);
    const content = line.slice(marker);
    const opening = /^(`+|~+)([^]*)$/.exec(content);
    if (opening) {
      const [, marks, rest] = opening as unknown as [string, string, string];
      if (marks.length >= 3 && (rest || marks[0] === "~") && !rest.includes("`")) {
        fence = { mark: marks[0]!, length: marks.length, quoted: line.slice(0, marker).includes(">") };
        continue;
      }
    }
    const plain = marker === leadingSpace(line);
    if (plain && line.startsWith("    ") && (fresh || indentedCode)) {
      indentedCode = true;
      fresh = false;
      continue;
    }
    if (!plain || fresh || indentedCode) start = begin + marker;
    indentedCode = false;
    // Marks never reach from one table cell into the next.
    if (content.startsWith("|")) start = begin + marker + content.lastIndexOf("|") + 1;
    fresh = false;
  }
  return fence || indentedCode ? null : Math.min(start, text.length);
}

function runLength(tail: string[], at: number) {
  let end = at;
  while (tail[end] === tail[at] && end < tail.length) end += 1;
  return end - at;
}

/** Past the code span opening at `at`, or null when it is not closed. */
function codeEnd(tail: string[], at: number) {
  const length = runLength(tail, at);
  let next = at + length;
  while (next < tail.length) {
    if (tail[next] !== "`") {
      next += 1;
      continue;
    }
    const closing = runLength(tail, next);
    next += closing;
    if (closing === length) return next;
  }
  return null;
}

/** A link is whole up to `end`, plain text, still without a `]` (`label`), or still without its address (`target`, its label ending at `end`). */
type Link = { kind: "whole" | "target"; end: number } | { kind: "plain" | "label" };

function linkAt(tail: string[], at: number): Link {
  let depth = 1;
  let next = at + 1;
  for (; ; next += 1) {
    if (next >= tail.length) return { kind: next - at > LONGEST_LABEL ? "plain" : "label" };
    const char = tail[next];
    if (char === "\\") next += 1;
    else if (char === "`") {
      const end = codeEnd(tail, next);
      if (end === null) return { kind: "label" };
      next = end - 1;
    } else if (char === "[") depth += 1;
    else if (char === "]") {
      depth -= 1;
      if (depth === 0) break;
    }
  }
  const end = next;
  if (end + 1 >= tail.length) return { kind: "target", end };
  if (tail[end + 1] !== "(") return { kind: "plain" };
  depth = 1;
  next = end + 2;
  while (next < tail.length) {
    const char = tail[next];
    if (char === "\\") next += 1;
    else if (char === "(") depth += 1;
    else if (char === ")") depth -= 1;
    else if (char === "\n") return { kind: "plain" };
    next += 1;
    if (depth === 0) return { kind: "whole", end: next };
  }
  return { kind: "target", end };
}

/** Whether a mark after `before` can open something: it starts a word. A star between digits is a product and an underscore in a name is part of it. */
const canFollow = (before: string | undefined) => before === undefined || isSpace(before) || before > "\x7f" || "([{\"'*_~".includes(before);

function finish(whole: string[]) {
  let tail = whole;
  const dropped = new Set<number>();
  let open: { mark: string; length: number; at: number }[] = [];
  let code = 0;
  let at = 0;
  while (at < tail.length) {
    const char = tail[at]!;
    const before = tail[at - 1];
    if (char === "\\") at += 2;
    else if (char === "`") {
      const closed = codeEnd(tail, at);
      if (closed !== null) {
        at = closed;
        continue;
      }
      const length = runLength(tail, at);
      let last = tail.length;
      // Half of the closing marks may be there.
      while (last > at + length && tail[last - 1] === "`") last -= 1;
      if (tail.slice(at + length, last).every(isSpace)) tail = tail.slice(0, at);
      else {
        tail = tail.slice(0, last);
        code = length;
      }
      break;
    } else if (char === "!" && tail[at + 1] === "[") {
      const link = linkAt(tail, at + 1);
      if (link.kind === "whole") at = link.end;
      else if (link.kind === "plain") at += 2;
      else {
        tail = tail.slice(0, at);
        break;
      }
    } else if (char === "[" && canFollow(before)) {
      const link = linkAt(tail, at);
      if (link.kind === "whole") at = link.end;
      else if (link.kind === "plain") at += 1;
      else if (at === 0 && tail.length <= 3) {
        // It may be the box of a task.
        tail = [];
        break;
      } else {
        dropped.add(at);
        if (link.kind === "target") tail = tail.slice(0, link.end);
        at += 1;
      }
    } else if (char === "h" && /^https?:\/\//.test(tail.slice(at, at + 8).join(""))) {
      while (at < tail.length && !isSpace(tail[at]) && !"*)>".includes(tail[at]!)) at += 1;
    } else if (char === "*" || char === "_" || char === "~") {
      const length = runLength(tail, at);
      const after = tail[at + length];
      const closes = before !== undefined && !isSpace(before) && (char !== "_" || after === undefined || !/[\p{L}\p{N}]/u.test(after));
      const opened = open.findLastIndex((entry) => entry.mark === char);
      if (closes && opened >= 0) {
        if (length >= open[opened]!.length) open = open.slice(0, opened);
        else if (after === undefined) {
          tail = tail.slice(0, at);
          break;
        }
      } else if (canFollow(before) && (char !== "~" || length === 2)) {
        // Nothing is marked yet.
        if (after === undefined) {
          tail = tail.slice(0, at);
          break;
        }
        if (!isSpace(after)) open.push({ mark: char, length, at });
      }
      at += length;
    } else at += 1;
  }
  if (tail === whole && dropped.size === 0 && open.length === 0) return null;
  let out = "";
  const starts: number[] = [];
  tail.forEach((char, index) => {
    if (open[starts.length]?.at === index) starts.push(out.length);
    if (!dropped.has(index)) out += char;
  });
  out += "`".repeat(code);
  for (let index = starts.length - 1; index >= 0; index -= 1) {
    const { mark, length } = open[index]!;
    const content = out.trimEnd().length;
    if (content <= starts[index]! + length) out = out.slice(0, starts[index]);
    else out = out.slice(0, content) + mark.repeat(length) + out.slice(content);
  }
  return out;
}

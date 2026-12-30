import type { ToolContent } from "~/api/types";
import { summed } from "./subagent";

export type DiffLine = {
  /** `end`: the line above it ends the file without a newline. */
  kind: "add" | "del" | "ctx" | "hunk" | "end";
  text: string;
  /** Where the line is in its file, when that is known: in the old one for a removed line. */
  number?: number;
};
type Counts = { additions: number; deletions: number };

const statsCache = new WeakMap<ToolContent, Counts>();

/** The lines of `text`; the newline that ends the last one starts no further line. */
function splitLines(text: string): string[] {
  if (text === "") return [];
  return (text.endsWith("\n") ? text.slice(0, -1) : text).split("\n");
}

/** The first line of each side in `@@ -12,3 +14,4 @@`. */
function hunkStart(line: string) {
  const match = /^@@ -(\d+)(?:,\d+)? \+(\d+)/.exec(line);
  return match ? { old: Number(match[1]), new: Number(match[2]) } : null;
}

function parseUnified(unified: string): DiffLine[] {
  const lines = splitLines(unified);
  if (!lines.some((line) => line.startsWith("@@"))) {
    return unified.startsWith("diff --git") ? [] : lines.map((text) => ({ kind: "add", text }));
  }
  const out: DiffLine[] = [];
  // Inside a hunk "--- " is a deleted line that begins with "-- ", such as a SQL comment.
  let inHunk = false;
  let at: { old: number; new: number } | null = null;
  const numbered = (kind: "add" | "del" | "ctx", text: string): DiffLine => {
    if (!at) return { kind, text };
    const number = kind === "del" ? at.old : at.new;
    if (kind !== "add") at.old++;
    if (kind !== "del") at.new++;
    return { kind, text, number };
  };
  for (const line of lines) {
    if (line.startsWith("diff --git")) inHunk = false;
    else if (line.startsWith("@@")) {
      inHunk = true;
      at = hunkStart(line);
      out.push({ kind: "hunk", text: line });
    } else if (!inHunk) continue;
    else if (line.startsWith("+")) out.push(numbered("add", line.slice(1)));
    else if (line.startsWith("-")) out.push(numbered("del", line.slice(1)));
    else if (line.startsWith("\\")) out.push({ kind: "end", text: "" });
    else out.push(numbered("ctx", line.startsWith(" ") ? line.slice(1) : line));
  }
  return out;
}

/** A kept or deleted line by its place in the old text, an inserted one by its place in the new. */
type Edit = { kind: "add" | "del" | "ctx"; at: number };

// The same algorithm as crates/verre-proto/src/diff.rs, so a collapsed row shows the same counts
// before and after its body arrives.
const WHOLE_CELLS = 4_000_000;
const PART_CELLS = 250_000;

function lineEdits(oldLines: string[], newLines: string[]): Edit[] {
  const ids = new Map<string, number>();
  const intern = (line: string) => {
    let id = ids.get(line);
    if (id === undefined) ids.set(line, (id = ids.size));
    return id;
  };
  const a = Int32Array.from(oldLines, intern);
  const b = Int32Array.from(newLines, intern);
  const edits: Edit[] = [];

  const replace = (aFrom: number, aTo: number, bFrom: number, bTo: number) => {
    for (let i = aFrom; i < aTo; i++) edits.push({ kind: "del", at: i });
    for (let j = bFrom; j < bTo; j++) edits.push({ kind: "add", at: j });
  };

  /** The longest common subsequence, exactly. */
  const table = (aFrom: number, aTo: number, bFrom: number, bTo: number) => {
    const m = aTo - aFrom;
    const n = bTo - bFrom;
    const width = n + 1;
    const dp = new Uint16Array((m + 1) * width);
    for (let i = m - 1; i >= 0; i--) {
      const row = i * width;
      const next = row + width;
      const line = a[aFrom + i]!;
      for (let j = n - 1; j >= 0; j--) {
        if (line === b[bFrom + j]!) dp[row + j] = dp[next + j + 1]! + 1;
        else {
          const down = dp[next + j]!;
          const right = dp[row + j + 1]!;
          dp[row + j] = down >= right ? down : right;
        }
      }
    }
    let i = 0;
    let j = 0;
    while (i < m && j < n) {
      if (a[aFrom + i]! === b[bFrom + j]!) {
        edits.push({ kind: "ctx", at: aFrom + i++ });
        j++;
      } else if (dp[(i + 1) * width + j]! >= dp[i * width + j + 1]!) edits.push({ kind: "del", at: aFrom + i++ });
      else edits.push({ kind: "add", at: bFrom + j++ });
    }
    replace(aFrom + i, aTo, bFrom + j, bTo);
  };

  /** Compares what lies between the lines each side holds once, in the longest order they share.
   * Without such a line the stretch counts as rewritten. */
  const split = (aFrom: number, aTo: number, bFrom: number, bTo: number) => {
    const seen = new Map<number, { old: number; new: number; place: number }>();
    const entry = (id: number) => {
      let found = seen.get(id);
      if (!found) seen.set(id, (found = { old: 0, new: 0, place: 0 }));
      return found;
    };
    for (let j = bFrom; j < bTo; j++) {
      const found = entry(b[j]!);
      found.new++;
      found.place = j;
    }
    for (let i = aFrom; i < aTo; i++) entry(a[i]!).old++;
    const shared: { old: number; new: number; before: number }[] = [];
    const tails: number[] = [];
    for (let i = aFrom; i < aTo; i++) {
      const found = seen.get(a[i]!)!;
      if (found.old !== 1 || found.new !== 1) continue;
      let low = 0;
      let high = tails.length;
      while (low < high) {
        const middle = (low + high) >> 1;
        if (shared[tails[middle]!]!.new < found.place) low = middle + 1;
        else high = middle;
      }
      tails[low] = shared.length;
      shared.push({ old: i, new: found.place, before: low > 0 ? tails[low - 1]! : -1 });
    }
    if (tails.length === 0) return replace(aFrom, aTo, bFrom, bTo);
    const anchors: { old: number; new: number }[] = [];
    for (let at = tails.at(-1)!; at >= 0; at = shared[at]!.before) anchors.push(shared[at]!);
    for (const anchor of anchors.reverse()) {
      compare(aFrom, anchor.old, bFrom, anchor.new, PART_CELLS);
      edits.push({ kind: "ctx", at: anchor.old });
      aFrom = anchor.old + 1;
      bFrom = anchor.new + 1;
    }
    compare(aFrom, aTo, bFrom, bTo, PART_CELLS);
  };

  const compare = (aFrom: number, aTo: number, bFrom: number, bTo: number, limit: number) => {
    while (aFrom < aTo && bFrom < bTo && a[aFrom] === b[bFrom]) {
      edits.push({ kind: "ctx", at: aFrom++ });
      bFrom++;
    }
    const end = aTo;
    while (aFrom < aTo && bFrom < bTo && a[aTo - 1] === b[bTo - 1]) {
      aTo--;
      bTo--;
    }
    if (aFrom === aTo || bFrom === bTo) replace(aFrom, aTo, bFrom, bTo);
    else if ((aTo - aFrom) * (bTo - bFrom) <= limit) table(aFrom, aTo, bFrom, bTo);
    else split(aFrom, aTo, bFrom, bTo);
    for (let i = aTo; i < end; i++) edits.push({ kind: "ctx", at: i });
  };

  compare(0, a.length, 0, b.length, WHOLE_CELLS);
  return edits;
}

/** Whether two texts of the same lines differ in the newline that ends them. */
function onlyEndingDiffers(oldText: string, newText: string) {
  const cut = (text: string) => (text.endsWith("\n") ? text.slice(0, -1) : text);
  return oldText !== "" && newText !== "" && oldText !== newText && cut(oldText) === cut(newText);
}

/** Nothing when no line differs. The texts may be parts of a file, so their lines go unnumbered. */
function lineDiff(oldText: string, newText: string): DiffLine[] {
  const a = splitLines(oldText);
  const b = splitLines(newText);
  if (onlyEndingDiffers(oldText, newText)) {
    const last = a.at(-1) ?? "";
    const out: DiffLine[] = a.slice(0, -1).map((text) => ({ kind: "ctx", text }));
    for (const [kind, text] of [["del", oldText], ["add", newText]] as const) {
      out.push({ kind, text: last });
      if (!text.endsWith("\n")) out.push({ kind: "end", text: "" });
    }
    return out;
  }
  const edits = lineEdits(a, b);
  if (edits.every((edit) => edit.kind === "ctx")) return [];
  return edits.map(({ kind, at }) => ({ kind, text: (kind === "add" ? b : a)[at]! }));
}

/** One row of a drawn diff: a line by its place, or unchanged lines left out until asked for. */
export type DiffRow = { at: number; hidden: number };

/** Unchanged lines kept on each side of a change. */
const CONTEXT = 3;
/** Fewer hidden lines than this are not worth a button. */
const FOLD = 4;

/** The rows of a diff with long unchanged stretches left out, but for those in `opened`, which holds
 * where each one starts. */
export function diffRows(lines: DiffLine[], opened: ReadonlySet<number>): DiffRow[] {
  const rows: DiffRow[] = [];
  const show = (from: number, to: number) => {
    for (let at = from; at < to; at++) rows.push({ at, hidden: 0 });
  };
  let at = 0;
  while (at < lines.length) {
    if (lines[at]!.kind !== "ctx") {
      show(at, at + 1);
      at++;
      continue;
    }
    let end = at;
    while (end < lines.length && lines[end]!.kind === "ctx") end++;
    const start = at === 0 ? 0 : at + CONTEXT;
    const stop = end === lines.length ? end : end - CONTEXT;
    if (stop >= start + FOLD && !opened.has(start)) {
      show(at, start);
      rows.push({ at: start, hidden: stop - start });
      show(stop, end);
    } else show(at, end);
    at = end;
  }
  return rows;
}

function blockStats(block: ToolContent): Counts {
  const cached = statsCache.get(block);
  if (cached) return cached;
  let result: Counts;
  if (block.type === "omitted") {
    let additions = 0;
    let deletions = 0;
    for (const file of block.files) {
      additions += file.additions;
      deletions += file.deletions;
    }
    result = { additions, deletions };
  } else if (block.type !== "diff") {
    result = { additions: 0, deletions: 0 };
  } else {
    result = { additions: 0, deletions: 0 };
    for (const line of diffLines(block)) {
      if (line.kind === "add") result.additions++;
      else if (line.kind === "del") result.deletions++;
    }
  }
  statsCache.set(block, result);
  return result;
}

export function diffStats(content: ToolContent[]) {
  let additions = 0;
  let deletions = 0;
  for (const block of summed(content)) {
    const stats = blockStats(block);
    additions += stats.additions;
    deletions += stats.deletions;
  }
  return { additions, deletions };
}

export function diffLines(block: Extract<ToolContent, { type: "diff" }>): DiffLine[] {
  if (block.unified) return parseUnified(block.unified);
  if (block.oldText === null) return splitLines(block.newText ?? "").map((text, index) => ({ kind: "add", text, number: index + 1 }));
  return lineDiff(block.oldText, block.newText ?? "");
}

/** Turns selected message text into a Markdown blockquote. Lines are kept as selected, including
 * indentation, trailing spaces and blank lines inside the selection, so quoted code keeps its shape. */
export function quoteMarkdown(selected: string): string {
  const lines = selected.replace(/\r\n?/g, "\n").split("\n");
  while (lines.length && !lines[0]!.trim()) lines.shift();
  while (lines.length && !lines.at(-1)!.trim()) lines.pop();
  return lines.map((line) => (line.trim() ? `> ${line}` : ">")).join("\n");
}

/** Inserts a block such as a quote between `start` and `end`, on lines of its own with a blank line
 * around it, and returns the caret position at the start of the paragraph after it. */
export function insertBlock(text: string, start: number, end: number, block: string): { text: string; caret: number } {
  const before = text.slice(0, start);
  const after = text.slice(end);
  const lead = before === "" || before.endsWith("\n\n") ? "" : before.endsWith("\n") ? "\n" : "\n\n";
  const tail = after.startsWith("\n\n") ? "" : after.startsWith("\n") ? "\n" : "\n\n";
  const head = before + lead + block;
  return { text: head + tail + after, caret: head.length + 2 };
}

/** Where `part` sits in `text`, taking the occurrence closest to `near`, or -1. */
export function nearestIndex(text: string, part: string, near: number) {
  const before = text.lastIndexOf(part, near);
  const after = text.indexOf(part, near);
  if (before < 0 || after < 0) return Math.max(before, after);
  return near - before <= after - near ? before : after;
}

/** The one stretch of `from` to replace, and with what, to turn it into `to`. */
export function changedRange(from: string, to: string) {
  const shorter = Math.min(from.length, to.length);
  let start = 0;
  while (start < shorter && from[start] === to[start]) start++;
  if (/[\uD800-\uDBFF]/.test(from[start - 1] ?? "")) start--;
  let kept = 0;
  while (kept < shorter - start && from[from.length - 1 - kept] === to[to.length - 1 - kept]) kept++;
  if (/[\uDC00-\uDFFF]/.test(from[from.length - kept] ?? "")) kept--;
  return { start, end: from.length - kept, text: to.slice(start, to.length - kept) };
}

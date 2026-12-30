/** What a command printed, as a terminal would leave it on screen (`crates/verre-client/src/terminal.rs`). */

export type TerminalColor = "red" | "green" | "yellow" | "blue" | "magenta" | "gray";

export interface TerminalStyle {
  color: TerminalColor | null;
  bold: boolean;
}

export interface TerminalSpan extends TerminalStyle {
  text: string;
}

const PLAIN: TerminalStyle = { color: null, bold: false };

const COLORS: (TerminalColor | null)[] = [null, "red", "green", "yellow", "blue", "magenta", "blue", null];

function apply(style: TerminalStyle, parameters: string): TerminalStyle {
  const codes = parameters.split(/[;:]/).map((code) => Number.parseInt(code, 10) || 0);
  for (let i = 0; i < codes.length; i += 1) {
    const code = codes[i]!;
    if (code === 0) style = PLAIN;
    else if (code === 1) style = { ...style, bold: true };
    else if (code === 2 || code === 90) style = { ...style, color: "gray" };
    else if (code === 22) style = { color: style.color === "gray" ? null : style.color, bold: false };
    else if (code === 39) style = { ...style, color: null };
    else if (code >= 30 && code <= 37) style = { ...style, color: COLORS[code - 30]! };
    else if (code >= 91 && code <= 97) style = { ...style, color: COLORS[code - 90]! };
    else if (code === 38 || code === 48) {
      // A colour of a larger palette: the first sixteen are the same, others have no name.
      const kind = codes[i + 1];
      const index = codes[i + 2] ?? 0;
      i += kind === 2 ? 4 : kind === 5 ? 2 : 1;
      if (code === 38 && kind === 5 && index < 16) style = apply(style, String(index < 8 ? 30 + index : 82 + index));
    }
  }
  return style;
}

/** One control code: a sequence with its parameters, a title or link up to its end, or a short one. */
const CONTROL = /\u001b(?:\[([^@-~]*)([@-~]|$)|\][^\u0007]*?(?:\u0007|\u001b\\|$)|[()#%].?|.|$)/suy;

/** Without the code fence an agent put around the whole of it. */
function unfenced(text: string): string {
  const match = /^[\r\n]*(`{3,})([^`\n]*)\n(.*)$/s.exec(text.replace(/[\r\n]+$/, ""));
  if (!match) return text;
  const [, fence, , body] = match as unknown as [string, string, string, string];
  if (!body.endsWith(fence)) return text;
  const inner = body.slice(0, -fence.length);
  if (inner && !inner.endsWith("\n")) return text;
  if (inner.split("\n").some((line) => line.trimStart().startsWith(fence))) return text;
  return inner.replace(/\n$/, "");
}

/** `text` in runs of one style: colours read, other control codes dropped, and a line that was
 * written over shown as it ended. */
export function terminalSpans(source: string): TerminalSpan[] {
  const text = unfenced(source);
  if (!/[\u001b\r\b]/.test(text)) return [{ text, ...PLAIN }];
  const out: TerminalSpan[] = [];
  let style = PLAIN;
  let line: { char: string; style: TerminalStyle }[] = [];
  let column = 0;
  const flush = () => {
    for (const { char, style: own } of line) {
      const last = out.at(-1);
      if (last && last.color === own.color && last.bold === own.bold) last.text += char;
      else out.push({ text: char, ...own });
    }
    line = [];
    column = 0;
  };
  for (let at = 0; at < text.length; ) {
    const char = String.fromCodePoint(text.codePointAt(at)!);
    if (char === "\u001b") {
      CONTROL.lastIndex = at;
      const [whole, parameters, final] = CONTROL.exec(text)!;
      if (final === "m") style = apply(style, parameters!);
      else if (final === "K" && parameters === "2") {
        line = [];
        column = 0;
      } else if (final === "K") line.length = Math.min(line.length, column);
      at += whole.length;
      continue;
    }
    at += char.length;
    if (char === "\r") column = 0;
    else if (char === "\b") column = Math.max(0, column - 1);
    else if (char === "\n") {
      line.push({ char, style: PLAIN });
      flush();
    } else {
      line[column] = { char, style };
      column += 1;
    }
  }
  flush();
  return out;
}

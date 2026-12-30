import { describe, expect, it } from "vitest";
import { terminalSpans } from "./terminalText";

const plain = (text: string) =>
  terminalSpans(text)
    .map((span) => span.text)
    .join("");

describe("terminalSpans", () => {
  it("reads colours and drops other codes", () => {
    const shown = terminalSpans("\u001b[32m✓\u001b[0m passed \u001b[1;31m2\u001b[22m\u001b[39m\u001b[?25l\u001b]0;title\u0007!");
    expect(shown.map((s) => [s.text, s.color, s.bold])).toEqual([
      ["✓", "green", false],
      [" passed ", null, false],
      ["2", "red", true],
      ["!", null, false],
    ]);
    const palette = terminalSpans("\u001b[38;5;9ma\u001b[38;2;1;2;3mb");
    expect(palette).toEqual([{ text: "ab", color: "red", bold: false }]);
  });

  it("shows how a line written over ended", () => {
    expect(plain("10%\r20%\r100%\ndone")).toBe("100%\ndone");
    expect(plain("long text\r\u001b[Kok")).toBe("ok");
    expect(plain("a\r\nb\r\n")).toBe("a\nb\n");
    expect(plain("\u001b[31")).toBe("");
    expect(plain("\u001b")).toBe("");
  });

  it("takes off a fence around everything", () => {
    expect(plain("```console\nok\n```")).toBe("ok");
    expect(plain("````\n```\nx\n```\n````\n")).toBe("```\nx\n```");
    for (const kept of ["```\na\n```\nb\n```\nc\n```", "```x```", "a\n```\nb\n```"]) expect(plain(kept)).toBe(kept);
  });
});

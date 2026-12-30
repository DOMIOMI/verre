import { expect, it } from "vitest";
import { revealHidden } from "./hiddenText";

it("spells out characters that hide or reorder text", () => {
  expect(revealHidden("rm -rf \u202e/tmp/cache\u202c")).toBe("rm -rf ⟨U+202E⟩/tmp/cache⟨U+202C⟩");
  expect(revealHidden("no\u200btes.txt")).toBe("no⟨U+200B⟩tes.txt");
  expect(revealHidden("safe\rrm x")).toBe("safe⟨U+000D⟩rm x");
  expect(revealHidden("tag\u{e0041}")).toBe("tag⟨U+E0041⟩");
  expect(revealHidden("a\u200db")).toBe("a⟨U+200D⟩b");
});

it("leaves ordinary writing alone", () => {
  for (const text of ["cat <<EOF\r\n\tline\nEOF", "👩\u200d💻 done", "می\u200cخواهم", "é ü 中文"]) expect(revealHidden(text)).toBe(text);
});

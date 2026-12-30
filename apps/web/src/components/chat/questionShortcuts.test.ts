import { describe, expect, it } from "vitest";
import { questionShortcutIndex } from "./questionShortcuts";

describe("questionShortcutIndex", () => {
  const card = new EventTarget();
  const choice = new EventTarget();
  const outside = new EventTarget();

  it("uses digit shortcuts from within the card", () => {
    const composedPath = () => [choice, card];
    expect(questionShortcutIndex({ key: "1", code: "Digit1", composedPath }, card)).toBe(0);
    expect(questionShortcutIndex({ key: "9", code: "Numpad9", composedPath }, card)).toBe(8);
  });

  it("ignores digits from outside the card, including portal content", () => {
    expect(questionShortcutIndex({ key: "1", code: "Digit1", composedPath: () => [outside] }, card)).toBeNull();
  });

  it("counts the number row where it types punctuation", () => {
    expect(questionShortcutIndex({ key: "é", code: "Digit2", composedPath: () => [card] }, card)).toBe(1);
  });

  it("ignores other keys within the card", () => {
    const composedPath = () => [choice, card];
    for (const key of ["0", "Enter", "ArrowRight"]) {
      expect(questionShortcutIndex({ key, code: key === "0" ? "Digit0" : key, composedPath }, card)).toBeNull();
    }
  });
});

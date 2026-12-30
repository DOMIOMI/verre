import { describe, expect, it } from "vitest";
import { changedRange, nearestIndex } from "./quote";

describe("changedRange", () => {
  it.each([
    ["see @alp here", "see @alpha.py here", { start: 8, end: 8, text: "ha.py" }],
    ["aa", "aaa", { start: 2, end: 2, text: "a" }],
    ["gone", "", { start: 0, end: 4, text: "" }],
    ["a😀b", "a😁b", { start: 1, end: 3, text: "😁" }],
  ])("%s -> %s", (from, to, change) => expect(changedRange(from, to)).toEqual(change));
});

describe("nearestIndex", () => {
  it("finds text that moved, taking the closest copy", () => {
    expect(nearestIndex("one two one", "one", 0)).toBe(0);
    expect(nearestIndex("one two one", "one", 9)).toBe(8);
    expect(nearestIndex("typed first one", "one", 0)).toBe(12);
    expect(nearestIndex("nothing", "one", 3)).toBe(-1);
  });
});

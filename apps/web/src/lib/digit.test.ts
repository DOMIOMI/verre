import { expect, it } from "vitest";
import { digitOf } from "./digit";

it("reads the number row by position where it types punctuation", () => {
  expect(digitOf({ key: "3", code: "Digit3" })).toBe(3);
  expect(digitOf({ key: "à", code: "Digit0" })).toBe(0);
  expect(digitOf({ key: "End", code: "Numpad1" })).toBeNull();
  expect(digitOf({ key: "a", code: "KeyQ" })).toBeNull();
});

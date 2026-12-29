import { expect, it } from "vitest";
import { boundedNumber } from "./NumberField";

it("clamps what was typed into range and rejects text that names no number", () => {
  expect(boundedNumber("3650", 1, 3650)).toBe(3650);
  expect(boundedNumber("99999", 1, 3650)).toBe(3650);
  expect(boundedNumber("9999999999", 0, 525_600)).toBe(525_600);
  expect(boundedNumber("-4", 0, 100)).toBe(0);
  expect(boundedNumber("7.6", 1, 100)).toBe(8);
  expect(boundedNumber(" ", 0, 100)).toBeNull();
  expect(boundedNumber("1e", 0, 100)).toBeNull();
});

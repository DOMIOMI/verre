import { describe, expect, it } from "vitest";
import { axisLabels } from "./visualizationChart";

const measure = (text: string) => [...text].reduce((sum, c) => sum + (c > "\u2fff" ? 11 : 6), 0);

describe("axisLabels", () => {
  it.each([
    ["dates", Array.from({ length: 24 }, (_, n) => `2026-01-${String(n + 1).padStart(2, "0")}`), 350],
    ["long names", Array.from({ length: 8 }, () => "\u5317\u4eac".repeat(5)), 640],
    ["long words", Array.from({ length: 8 }, () => "Customer support team"), 340],
  ])("never lets %s touch", (_, labels, width) => {
    const shown = axisLabels(labels, (at) => 30 + (at * width) / (labels.length - 1), 30, 30 + width, measure);
    expect([shown[0]!.index, shown.at(-1)!.index]).toEqual([0, labels.length - 1]);
    for (const [at, label] of shown.entries()) {
      expect(label.x).toBeGreaterThanOrEqual(at ? shown[at - 1]!.x + shown[at - 1]!.width + 8 : 30);
      expect(label.x + label.width).toBeLessThanOrEqual(30 + width);
    }
  });
});

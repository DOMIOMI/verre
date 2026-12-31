import { expect, it } from "vitest";
import { BUILT_IN_THEMES, contrastRatio, customTokens, lowContrastRatio, parseThemeJson } from "./themes";

const imported = (colors: Record<string, string>) => {
  const result = parseThemeJson(JSON.stringify({ version: 1, name: "x", colors }));
  if (!result.ok) throw new Error(result.error);
  return result;
};

it("names the colours it had to leave out", () => {
  expect(imported({ canvas: "#ffffff", text: "#111111", sidebar: "not-a-colour" }).ignored).toEqual(["sidebar"]);
  expect(imported({ canvas: "#ffffff", text: "#111111" }).ignored).toBeUndefined();
});

it("measures when imported text would be hard to read", () => {
  const { theme } = imported({ canvas: "#ffffff", text: "#eeeeee" });
  expect(lowContrastRatio(customTokens(theme, "light"))).toBeLessThan(1.5);
  const readable = imported({ canvas: "#ffffff", text: "#111111" }).theme;
  expect(lowContrastRatio(customTokens(readable, "light"))).toBeNull();
});

/** A palette colour as sRGB, without a browser to ask: hex, `oklch()` and the mixes of `completeTokens`. */
function channels(color: string): number[] {
  const hex = /^#([0-9a-f]{6})$/i.exec(color)?.[1];
  if (hex) return [0, 2, 4].map((at) => Number.parseInt(hex.slice(at, at + 2), 16) / 255);
  const mixed = /^color-mix\(in srgb, (.+) ([\d.]+)%, (.+)\)$/.exec(color);
  if (mixed) {
    const [a, share, b] = [channels(mixed[1]!), Number(mixed[2]) / 100, channels(mixed[3]!)];
    return a.map((value, at) => value * share + b[at]! * (1 - share));
  }
  const [l, c, h] = /^oklch\(([\d.]+) ([\d.]+) ([\d.]+)\)$/.exec(color)!.slice(1).map(Number) as [number, number, number];
  const [a, b] = [c * Math.cos((h * Math.PI) / 180), c * Math.sin((h * Math.PI) / 180)];
  const long = (l + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const medium = (l - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const short = (l - 0.0894841775 * a - 1.291485548 * b) ** 3;
  return [
    4.0767416621 * long - 3.3077115913 * medium + 0.2309699292 * short,
    -1.2684380046 * long + 2.6097574011 * medium - 0.3413193965 * short,
    -0.0041960863 * long - 0.7034186147 * medium + 1.707614701 * short,
  ].map((value) => Math.min(1, Math.max(0, value <= 0.0031308 ? 12.92 * value : 1.055 * value ** (1 / 2.4) - 0.055)));
}

const toHex = (color: string) => `#${channels(color).map((value) => Math.round(value * 255).toString(16).padStart(2, "0")).join("")}`;

it.each(BUILT_IN_THEMES.flatMap(({ id, light, dark }) => [[id, "light", light] as const, [id, "dark", dark] as const]))(
  "keeps buttons and small sidebar text readable in %s %s",
  (_id, _mode, tokens) => {
    for (const [text, ground] of [
      ["primaryForeground", "primary"],
      ["messageActionForeground", "messageAction"],
      ["mutedForeground", "background"],
      ["sidebarMutedForeground", "sidebar"],
      ["sidebarMutedForeground", "sidebarRowHover"],
      ["sidebarMutedForeground", "sidebarRowActive"],
    ] as const) {
      expect(contrastRatio(toHex(tokens[text]), toHex(tokens[ground])), `${text} on ${ground}`).toBeGreaterThanOrEqual(4.5);
    }
  },
);

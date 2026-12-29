import { expect, it } from "vitest";
import { customTokens, lowContrastRatio, parseThemeJson } from "./themes";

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

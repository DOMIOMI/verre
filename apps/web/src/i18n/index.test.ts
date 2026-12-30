import { expect, it, vi } from "vitest";

vi.mock("~/state/prefs", () => ({
  LOCALES: ["en", "zh", "fr"],
  resolvedLanguage: () => "en",
  usePrefs: { subscribe: () => undefined, getState: () => ({ language: "en" }) },
}));
const { ensureLocale, translate } = await import(".");

it("words a count the way its language does", async () => {
  await Promise.all([ensureLocale("fr"), ensureLocale("zh")]);
  const files = (lang: "en" | "fr" | "zh", n: number) => translate(lang, "changes.folderFiles", { n });
  expect([files("en", 0), files("en", 1), files("en", 2)]).toEqual(["0 files", "1 file", "2 files"]);
  expect([files("fr", 0), files("fr", 1), files("fr", 2)]).toEqual(["0 fichier", "1 fichier", "2 fichiers"]);
  expect(files("zh", 1)).toBe("1 个文件");
  expect(translate("en", "fold.steps", { n: 1 })).toBe("1 step");
});

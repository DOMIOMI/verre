// Writes the translations and built-in themes of the web UI as JSON for the native app, so both
// read one source. Run after changing apps/web/src/i18n or apps/web/src/styles/themes.ts:
//   node scripts/gen-native-assets.mjs
// `--check` fails instead of writing when the committed files are out of date.

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = (path) => import(pathToFileURL(join(root, "apps/web/src", path)).href);

const locales = { en: "en", zh: "zh", "zh-Hant": "zhHant", ja: "ja", ko: "ko", es: "es", de: "de", fr: "fr" };
const messages = {};
for (const [locale, name] of Object.entries(locales)) {
  messages[locale] = (await source(`i18n/${locale}.ts`))[name];
}

const themes = await source("styles/themes.ts");
const palettes = themes.BUILT_IN_THEMES.map(({ id, nameKey, category, swatch, light, dark }) => ({
  id,
  nameKey,
  category,
  swatch,
  light,
  dark,
}));

// What the web derives from custom theme seeds, so the Rust derivation can be checked against it.
const seeds = [
  { background: "#faf7f0", sidebar: "#f2ede2", primary: "#c96442", foreground: "#2b2723", card: "#fffdf8", messageSurface: "#ede6d8" },
  { background: "#101418", sidebar: "#0c0f12", primary: "#7aa2f7", foreground: "#d7dde5", card: "#161b21", messageSurface: "#1f262e" },
  { background: "oklch(0.98 0.01 325)", sidebar: "#eee", primary: "#ffd500", foreground: "#111111", card: "#ffffff", messageSurface: "#f0f0f0" },
];
const vectors = seeds.flatMap((seed) =>
  ["light", "dark"].map((mode) => ({ seed, mode, tokens: themes.completeTokens(seed, mode) })),
);

const outputs = {
  "crates/verre-client/assets/i18n.json": messages,
  "crates/verre-client/assets/themes.json": { defaultThemeId: themes.DEFAULT_THEME_ID, themes: palettes, vectors },
};

let stale = false;
for (const [path, value] of Object.entries(outputs)) {
  const text = `${JSON.stringify(value, null, 1)}\n`;
  const file = join(root, path);
  if (process.argv.includes("--check")) {
    let current = "";
    try {
      current = readFileSync(file, "utf8").replace(/\r\n/g, "\n");
    } catch {
      // Missing counts as stale.
    }
    if (current !== text) {
      console.error(`${path} is out of date; run node scripts/gen-native-assets.mjs`);
      stale = true;
    }
  } else {
    writeFileSync(file, text);
    console.log(path);
  }
}
process.exit(stale ? 1 : 0);

// Writes the translations and built-in themes of the web UI as JSON for the native app, so both
// read one source. Run after changing apps/web/src/i18n or apps/web/src/styles/themes.ts:
//   node scripts/gen-native-assets.mjs
// `--check` fails instead of writing when the committed files are out of date.

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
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

// Agent marks, drawn in AgentIcon.tsx. Single-colour ones are tinted by the native app; the
// others carry their colours, one file per appearance.
const tsx = readFileSync(join(root, "apps/web/src/components/AgentIcon.tsx"), "utf8").replace(/\r\n/g, "\n");
const attribute = { fillRule: "fill-rule", clipRule: "clip-rule", strokeWidth: "stroke-width", strokeLinecap: "stroke-linecap", strokeLinejoin: "stroke-linejoin" };

function paint(classes, dark) {
  const out = {};
  for (const token of classes.split(/\s+/)) {
    const variant = token.startsWith("dark:");
    if (variant && !dark) continue;
    const match = /^(fill|stroke)-(.+)$/.exec(variant ? token.slice(5) : token);
    if (!match) continue;
    const [, property, value] = match;
    out[property] = value === "current" ? "#000000" : value === "none" ? "none" : value.slice(1, -1);
  }
  return Object.entries(out).map(([key, value]) => ` ${key}="${value}"`).join("");
}

function svg(source, dark) {
  const body = source
    .replace(/\s*\{\.\.\.props\}/g, "")
    .replace(/\s*className=\{cn\("([^"]*)",\s*className\)\}/g, (_, classes) => paint(classes, dark))
    .replace(/\s*className="([^"]*)"/g, (_, classes) => paint(classes, dark))
    .replace(/<svg/, '<svg xmlns="http://www.w3.org/2000/svg"')
    .replace(/\b(fillRule|clipRule|strokeWidth|strokeLinecap|strokeLinejoin)=/g, (_, name) => `${attribute[name]}=`)
    .replace(/\n\s*/g, "\n");
  return `${body}\n`;
}

/** The only colour of a mark. Black stands for the text colour, which other colours override. */
function oneColor(text) {
  const colors = new Set(text.match(/#[0-9a-fA-F]{3,6}\b/g)?.map((color) => color.toLowerCase()));
  colors.delete("#000000");
  return colors.size === 1 ? [...colors][0] : undefined;
}

const marks = new Map(
  [...tsx.matchAll(/function (\w+Mark)\([^)]*\) \{\n\s*return \(\n\s*(<svg[\s\S]*?<\/svg>)\n\s*\);/g)].map((m) => [m[1], m[2]]),
);
const table = /const marks[\s\S]*?> = \{\n([\s\S]*?)\n\};/.exec(tsx)[1];
const agentIcons = [];
for (const [, quoted, bare, mark] of table.matchAll(/(?:"([^"]+)"|(\w+)):\s*(\w+),/g)) {
  const id = quoted ?? bare;
  const source = marks.get(mark);
  if (!source) throw new Error(`no SVG for ${mark}`);
  // The Antigravity mark wraps a bitmap, which the native app loads directly.
  if (source.includes("<image")) continue;
  const colored = /#[0-9a-fA-F]{3,6}/.test(source);
  const [light, dark] = [svg(source, false), svg(source, true)];
  const tint = colored ? [oneColor(light), oneColor(dark)] : [];
  if (tint.length && tint.every(Boolean)) {
    // Drawn as a mask in its colour, which stays sharp at any size.
    agentIcons.push({ id, colored, tint });
    outputs[`apps/native/assets/agents/${id}.svg`] = light;
  } else if (colored) {
    agentIcons.push({ id, colored });
    // GPUI rasterizes a picture at twice its own size and shrinks it without mipmaps, so a
    // large viewBox would come out jagged.
    outputs[`apps/native/assets/agents/${id}.svg`] = light.replace("<svg", '<svg width="16" height="16"');
    outputs[`apps/native/assets/agents/${id}.dark.svg`] = dark.replace("<svg", '<svg width="16" height="16"');
  } else {
    agentIcons.push({ id, colored });
    outputs[`apps/native/assets/agents/${id}.svg`] = light;
  }
}
outputs["apps/native/assets/agents/index.json"] = { agents: agentIcons };

let stale = false;
for (const [path, value] of Object.entries(outputs)) {
  const text = typeof value === "string" ? value : `${JSON.stringify(value, null, 1)}\n`;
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
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, text);
    console.log(path);
  }
}
process.exit(stale ? 1 : 0);

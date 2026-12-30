// Writes assets/locales/<code>.json, one complete message file per UI language, for the native app.
//   node scripts/merge-locales.mjs
// German and English are merged from the shared file and the feature files (the shape of
// collectMessages() in src/i18n/index.ts); every other language is its file in locales/extra.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const src = path.join(root, "src");
const sharedDir = path.join(src, "i18n", "locales");
const extraDir = path.join(sharedDir, "extra");
const featuresDir = path.join(src, "features");
const outDir = path.join(root, "assets", "locales");

const SOURCE_LANGUAGES = ["de", "en"];
// Same list and order as LANGUAGES in crates/musify-core/src/i18n/mod.rs.
const EXTRA_LANGUAGES = [
  "fr",
  "es",
  "it",
  "pt",
  "nl",
  "pl",
  "cs",
  "sv",
  "da",
  "nb",
  "fi",
  "hu",
  "ro",
  "el",
  "uk",
  "ru",
  "tr",
  "ja",
  "ko",
  "zh-CN",
  "zh-TW",
  "hi",
  "id",
  "vi",
  "th",
];

const readJson = (file) => JSON.parse(fs.readFileSync(file, "utf8"));

function sourceTree(language) {
  const merged = readJson(path.join(sharedDir, `${language}.json`));
  for (const feature of fs.readdirSync(featuresDir).sort()) {
    const file = path.join(featuresDir, feature, "locales", `${language}.json`);
    if (!fs.existsSync(file)) continue;
    for (const [key, value] of Object.entries(readJson(file))) {
      if (key in merged) throw new Error(`duplicate top-level key "${key}" in ${feature}`);
      merged[key] = value;
    }
  }
  return merged;
}

const unlisted = fs
  .readdirSync(extraDir)
  .filter((file) => file.endsWith(".json") && !EXTRA_LANGUAGES.includes(file.slice(0, -5)));
if (unlisted.length > 0) throw new Error(`languages missing from the list: ${unlisted.join(", ")}`);

fs.mkdirSync(outDir, { recursive: true });
const write = (language, tree) =>
  fs.writeFileSync(path.join(outDir, `${language}.json`), JSON.stringify(tree, null, 2) + "\n");

for (const language of SOURCE_LANGUAGES) write(language, sourceTree(language));
for (const language of EXTRA_LANGUAGES) write(language, readJson(path.join(extraDir, `${language}.json`)));
console.log(`wrote ${SOURCE_LANGUAGES.length + EXTRA_LANGUAGES.length} files to ${outDir}`);

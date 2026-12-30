// Writes the list of all icons in assets/icons to crates/musify-ui/src/icon_names.rs. The icons are
// Lucide's (ISC, https://lucide.dev): put the downloaded SVG there with "#000" for "currentColor".
//
// Usage: node scripts/icon-list.mjs
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const rust = join(root, "crates", "musify-ui", "src", "icon_names.rs");
const names = readdirSync(join(root, "assets", "icons")).map((file) => file.replace(".svg", "")).sort();
const pascal = (name) => name.replace(/(^|-)(.)/g, (_, _dash, letter) => letter.toUpperCase());
const list = names.map((name) => `    ${pascal(name)} => "${name}",`).join("\n");
writeFileSync(rust, readFileSync(rust, "utf8").replace(/\nicons! \{\n[^}]*\}/, `\nicons! {\n${list}\n}`));

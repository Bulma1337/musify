// Writes the Lucide icons (ISC) the app uses as SVG files to assets/icons/<kebab-name>.svg, and the
// list of all of them to crates/musify-ui/src/icon_names.rs.
// Usage: node scripts/export-icons.mjs [Name …]   (names as in lucide-react)
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import * as icons from "lucide-react";

for (const name of process.argv.slice(2)) {
  if (!icons[name]) throw new Error(`no icon ${name}`);
  const file = name.replace(/([a-z])([A-Z0-9])/g, "$1-$2").replace(/([0-9])([A-Z])/g, "$1-$2").toLowerCase();
  const svg = renderToStaticMarkup(createElement(icons[name], { size: 24 }))
    .replace(/ class="[^"]*"/, "")
    .replace(/ aria-hidden="true"/, "")
    .replace(/currentColor/g, "#000");
  writeFileSync(`assets/icons/${file}.svg`, `${svg}\n`);
}

const rust = "crates/musify-ui/src/icon_names.rs";
const names = readdirSync("assets/icons").map((file) => file.replace(".svg", "")).sort();
const pascal = (name) => name.replace(/(^|-)(.)/g, (_, _dash, letter) => letter.toUpperCase());
const list = names.map((name) => `    ${pascal(name)} => "${name}",`).join("\n");
writeFileSync(rust, readFileSync(rust, "utf8").replace(/\nicons! \{\n[^}]*\}/, `\nicons! {\n${list}\n}`));

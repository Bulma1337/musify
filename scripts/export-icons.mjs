// Writes the Lucide icons (ISC) the app uses as SVG files to assets/icons/<kebab-name>.svg.
// Usage: node scripts/export-icons.mjs Name [Name …]   (names as in lucide-react)
import { writeFileSync } from "node:fs";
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
  // Filled variant for the icons that are drawn filled when active (Tailwind `fill-current`).
  if (["Heart", "Play", "Pause", "SkipBack", "SkipForward", "Pin", "Square"].includes(name)) {
    writeFileSync(`assets/icons/${file}-filled.svg`, `${svg.replace('fill="none"', 'fill="#000"')}\n`);
  }
}

// Writes latest.json, which installed copies read to find a new version, beside the signed setup.
// Usage: node latest-json.mjs <folder with the setup and its .sig> <tag, e.g. v2.0.0>
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const [folder, tag] = process.argv.slice(2);
const version = tag.replace(/^v/, "");
const setup = readdirSync(folder).find((file) => file.endsWith("-setup.exe"));
if (setup !== `Musify_${version}_x64-setup.exe`) throw new Error(`tag ${tag} does not fit ${setup}`);

const release = {
  version,
  notes: `https://github.com/Bulma1337/musify/releases/tag/${tag}`,
  pub_date: new Date().toISOString(),
  platforms: {
    "windows-x86_64": {
      url: `https://github.com/Bulma1337/musify/releases/download/${tag}/${setup}`,
      signature: readFileSync(join(folder, `${setup}.sig`), "utf8").trim(),
    },
  },
};
writeFileSync(join(folder, "latest.json"), `${JSON.stringify(release, null, 2)}\n`);

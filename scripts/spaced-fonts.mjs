// Prepares the Figtree files in assets/fonts for GPUI. Figtree has no reserved font name (OFL).
//
// 1. GPUI has no letter spacing: "Figtree Tight", "Loose", "Looser" and "Loosest" are the same letters
//    with -0.025 em, 0.025 em, 0.05 em and 0.14 em (the first three are Tailwind's tracking-tight,
//    -wide and -wider; Windows takes "Wide" in a name for the width of the font).
// 2. Browsers round the height of a line's letters to whole pixels, GPUI does not, so most text sat a
//    pixel lower. Slightly other ascents and descents put it back; headings need less of it.
//
// Usage: node scripts/spaced-fonts.mjs
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const dir = join(resolve(import.meta.dirname, ".."), "assets", "fonts");
const VARIANTS = [
  { name: "Tight", spacing: -0.025, weights: ["Bold", "ExtraBold", "Black"] },
  { name: "Loose", spacing: 0.025, weights: ["Bold"] },
  { name: "Looser", spacing: 0.05, weights: ["Bold"] },
  { name: "Loosest", spacing: 0.14, weights: ["Bold"] },
];
const WEIGHTS = ["Regular", "Medium", "SemiBold", "Bold", "ExtraBold", "Black"];
/** Figtree's own, in thousandths of the font size, and how far the text moves up. */
const ASCENT = 950;
const DESCENT = 250;
const RAISE = 32;
const RAISE_HEADINGS = 10;

const pad = (buffer) => Buffer.concat([buffer, Buffer.alloc((4 - (buffer.length % 4)) % 4)]);
const checksum = (buffer) => {
  let sum = 0;
  for (let at = 0; at < buffer.length; at += 4) sum = (sum + buffer.readUInt32BE(at)) >>> 0;
  return sum;
};

function readTables(font) {
  const tables = new Map();
  for (let i = 0; i < font.readUInt16BE(4); i++) {
    const at = 12 + i * 16;
    const start = font.readUInt32BE(at + 8);
    const table = font.subarray(start, start + font.readUInt32BE(at + 12));
    tables.set(font.toString("latin1", at, at + 4), Buffer.from(table));
  }
  return tables;
}

function space(tables, em) {
  const upem = tables.get("head").readUInt16BE(18);
  const count = tables.get("hhea").readUInt16BE(34);
  const metrics = tables.get("hmtx");
  for (let i = 0; i < count; i++) {
    const advance = metrics.readUInt16BE(i * 4);
    // Marks without a width stay on their letter.
    if (advance > 0) metrics.writeUInt16BE(Math.max(1, Math.round(advance + em * upem)), i * 4);
  }
  // Tables that repeat the old widths.
  for (const name of ["hdmx", "LTSH", "VDMX", "DSIG"]) tables.delete(name);
}

function raise(tables, by) {
  const upem = tables.get("head").readUInt16BE(18);
  const [ascent, descent] = [ASCENT - by, -DESCENT - by].map((value) => Math.round((value * upem) / 1000));
  tables.get("hhea").writeInt16BE(ascent, 4);
  tables.get("hhea").writeInt16BE(descent, 6);
  tables.get("OS/2").writeInt16BE(ascent, 68);
  tables.get("OS/2").writeInt16BE(descent, 70);
}

/** Family names with the variant added, so Windows treats it as a family of its own. */
function rename(tables, variant) {
  const table = tables.get("name");
  const storage = table.readUInt16BE(4);
  const records = [];
  for (let i = 0; i < table.readUInt16BE(2); i++) {
    const at = 6 + i * 12;
    const ids = [0, 2, 4, 6].map((offset) => table.readUInt16BE(at + offset));
    if (ids[0] !== 3) continue;
    const start = storage + table.readUInt16BE(at + 10);
    const text = Buffer.from(table.subarray(start, start + table.readUInt16BE(at + 8)))
      .swap16()
      .toString("utf16le");
    const renamed = [1, 3, 4, 6, 16, 21].includes(ids[3])
      ? text.replace("Figtree", ids[3] === 6 ? `Figtree${variant}` : `Figtree ${variant}`)
      : text;
    records.push({ ids, data: Buffer.from(renamed, "utf16le").swap16() });
  }
  const head = Buffer.alloc(6 + records.length * 12);
  head.writeUInt16BE(records.length, 2);
  head.writeUInt16BE(head.length, 4);
  let offset = 0;
  records.forEach(({ ids, data }, i) => {
    [...ids, data.length, offset].forEach((value, j) => head.writeUInt16BE(value, 6 + i * 12 + j * 2));
    offset += data.length;
  });
  tables.set("name", Buffer.concat([head, ...records.map((r) => r.data)]));
}

function writeFont(tables) {
  const names = [...tables.keys()].sort();
  const log = Math.floor(Math.log2(names.length));
  const head = Buffer.alloc(12 + names.length * 16);
  head.writeUInt32BE(0x00010000, 0);
  [names.length, 16 << log, log, names.length * 16 - (16 << log)].forEach((v, i) => head.writeUInt16BE(v, 4 + i * 2));
  tables.get("head").writeUInt32BE(0, 8);
  const parts = [];
  let offset = head.length;
  names.forEach((name, i) => {
    const table = tables.get(name);
    const padded = pad(table);
    head.write(name, 12 + i * 16, "latin1");
    [checksum(padded), offset, table.length].forEach((v, j) => head.writeUInt32BE(v, 16 + i * 16 + j * 4));
    parts.push(padded);
    offset += padded.length;
  });
  const font = Buffer.concat([head, ...parts]);
  const headAt = head.readUInt32BE(12 + names.indexOf("head") * 16 + 8);
  font.writeUInt32BE((0xb1b0afba - checksum(font)) >>> 0, headAt + 8);
  return font;
}

for (const weight of WEIGHTS) {
  const file = join(dir, `Figtree-${weight}.ttf`);
  const tables = readTables(readFileSync(file));
  raise(tables, RAISE);
  writeFileSync(file, writeFont(tables));
}
for (const { name, spacing, weights } of VARIANTS)
  for (const weight of weights) {
    const tables = readTables(readFileSync(join(dir, `Figtree-${weight}.ttf`)));
    space(tables, spacing);
    rename(tables, name);
    raise(tables, name === "Tight" ? RAISE_HEADINGS : RAISE);
    const file = `Figtree${name}-${weight}.ttf`;
    writeFileSync(join(dir, file), writeFont(tables));
    console.log(`wrote ${file}`);
  }

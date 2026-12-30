// Writes how every UI language writes dates, numbers and "3 days ago" to assets/intl.json, taken
// from the Intl data of Node (CLDR, the same as in browsers). The app reads only this file.
// Also writes the plural forms of many numbers as a fixture for the tests of the plural rules.
//
// Usage: node scripts/export-intl.mjs
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const languages = readdirSync(join(root, "assets", "locales"))
  .map((file) => file.replace(/\.json$/, ""))
  .sort();

const range = (count, make) => Array.from({ length: count }, (_, index) => make(index));
const utc = (year, month, day) => new Date(Date.UTC(year, month, day));

/** One pattern per month with `{d}` (or `{dd}`) and `{y}`; fails if any day of a year would differ. */
function datePatterns(language, options) {
  const format = new Intl.DateTimeFormat(language, { ...options, timeZone: "UTC" });
  const yearOffset = yearOffsetOf(language);
  const patterns = range(12, (month) => {
    // Only purely numeric dates pad the day ("05.03.2024").
    const padded = format.formatToParts(utc(2024, month, 5)).find(({ type }) => type === "day").value === "05";
    return format
      .formatToParts(utc(2024, month, 23))
      .map(({ type, value }) => (type === "day" ? (padded ? "{dd}" : "{d}") : type === "year" ? "{y}" : value))
      .join("")
      // What format() writes instead of the narrow no-break space of the parts.
      .replaceAll("\u202f", " ");
  });
  for (let at = Date.UTC(2023, 0, 1); at < Date.UTC(2025, 0, 1); at += 86_400_000) {
    const date = new Date(at);
    const day = String(date.getUTCDate());
    const made = patterns[date.getUTCMonth()]
      .replace("{dd}", day.padStart(2, "0"))
      .replace("{d}", day)
      .replace("{y}", String(date.getUTCFullYear() + yearOffset));
    if (made !== format.format(date)) throw new Error(`${language}: ${made} is not ${format.format(date)}`);
  }
  return patterns;
}

/** Thai dates count years from the birth of Buddha. */
function yearOffsetOf(language) {
  const part = new Intl.DateTimeFormat(language, { year: "numeric", timeZone: "UTC" })
    .formatToParts(utc(2024, 5, 1))
    .find(({ type }) => type === "year");
  return Number(part.value) - 2024;
}

const names = (language, options, dates) => {
  const format = new Intl.DateTimeFormat(language, { ...options, timeZone: "UTC" });
  return dates.map((date) => format.format(date));
};

function numbers(language) {
  const format = new Intl.NumberFormat(language, { maximumFractionDigits: 3 });
  const part = (value, type) => format.formatToParts(value).find((p) => p.type === type)?.value;
  const rules = {
    decimal: part(1.5, "decimal"),
    group: part(12_345_678, "group"),
    minus: part(-1, "minusSign"),
    // The smallest number of digits that is grouped; Hindi groups in pairs after the first three.
    groupFrom: format.format(1234).length > 4 ? 4 : 5,
    pairs: format.format(1_234_567).split(part(12_345_678, "group")).length === 3 && language === "hi",
  };
  for (const value of [0, 7, 999, 1000, 9999, 12_345, 123_456, 1_234_567, 123_456_789, -4321.125, 0.5]) {
    const [whole, fraction] = String(Math.abs(value)).split(".");
    let grouped = whole;
    if (whole.length >= rules.groupFrom) {
      const head = whole.slice(0, -3);
      grouped = head.replace(rules.pairs ? /\B(?=(\d{2})+$)/g : /\B(?=(\d{3})+$)/g, rules.group);
      grouped += rules.group + whole.slice(-3);
    }
    const made = (value < 0 ? rules.minus : "") + grouped + (fraction ? rules.decimal + fraction : "");
    if (made !== format.format(value)) throw new Error(`${language}: ${made} is not ${format.format(value)}`);
  }
  return rules;
}

const months = range(12, (month) => utc(2024, month, 15));
// 2024-01-01 was a Monday.
const weekdays = range(7, (day) => utc(2024, 0, 1 + day));
const out = {};
for (const language of languages) {
  const ago = new Intl.RelativeTimeFormat(language, { numeric: "auto" });
  out[language] = {
    yearOffset: yearOffsetOf(language),
    dates: {
      long: datePatterns(language, { day: "numeric", month: "long", year: "numeric" }),
      short: datePatterns(language, { day: "numeric", month: "short", year: "numeric" }),
      medium: datePatterns(language, { dateStyle: "medium" }),
      dayMonth: datePatterns(language, { day: "numeric", month: "short" }),
    },
    months: {
      long: names(language, { month: "long" }, months),
      short: names(language, { month: "short" }, months),
      narrow: names(language, { month: "narrow" }, months),
    },
    weekdays: {
      long: names(language, { weekday: "long" }, weekdays),
      short: names(language, { weekday: "short" }, weekdays),
    },
    thisMinute: ago.format(0, "minute"),
    hoursAgo: range(12, (index) => ago.format(-1 - index, "hour")),
    daysAgo: range(30, (index) => ago.format(-1 - index, "day")),
    numbers: numbers(language),
  };
}
const file = join(root, "assets", "intl.json");
writeFileSync(file, `${JSON.stringify(out)}\n`);
console.log(`wrote ${languages.length} languages, ${Math.round(readFileSync(file).length / 1024)} KB`);

const values = [...range(131, (n) => n), 1000, 1001, 1002, 1005, 1_000_000, 2_000_000, 1.5, 0.5, 2.3];
const plurals = Object.fromEntries(
  languages.map((language) => {
    const rules = new Intl.PluralRules(language);
    return [language, values.map((value) => rules.select(value)).join(" ")];
  }),
);
writeFileSync(
  join(root, "crates", "musify-core", "tests", "fixtures", "plurals.json"),
  `${JSON.stringify({ values, plurals }, null, 1).replace(/\n\s+(?=[\d.]+[,\n])/g, " ")}\n`,
);

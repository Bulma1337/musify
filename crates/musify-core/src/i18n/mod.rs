//! The UI texts (`src/i18n/index.ts`): 27 languages, i18next-style keys, `{{name}}` placeholders
//! and plural suffixes, with English filling any gap.
//!
//! The files in `assets/locales` are compiled in. A language is parsed into a flat map the first
//! time it is asked for, so only the chosen one and English ever cost anything.

pub mod format;
pub mod plural;

use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

use self::plural::Category;

/// The UI languages, each named in itself. German and English are the source languages.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("de", "Deutsch"),
    ("en", "English"),
    ("fr", "Français"),
    ("es", "Español"),
    ("it", "Italiano"),
    ("pt", "Português"),
    ("nl", "Nederlands"),
    ("pl", "Polski"),
    ("cs", "Čeština"),
    ("sv", "Svenska"),
    ("da", "Dansk"),
    ("nb", "Norsk bokmål"),
    ("fi", "Suomi"),
    ("hu", "Magyar"),
    ("ro", "Română"),
    ("el", "Ελληνικά"),
    ("uk", "Українська"),
    ("ru", "Русский"),
    ("tr", "Türkçe"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("zh-CN", "简体中文"),
    ("zh-TW", "繁體中文"),
    ("hi", "हिन्दी"),
    ("id", "Bahasa Indonesia"),
    ("vi", "Tiếng Việt"),
    ("th", "ไทย"),
];

/// Position of English in [`LANGUAGES`].
const ENGLISH: usize = 1;

macro_rules! bundled {
    ($($code:literal),+ $(,)?) => {
        [$(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/locales/", $code, ".json"))),+]
    };
}

/// The message files, in the order of [`LANGUAGES`] (`scripts/merge-locales.mjs` writes them).
const SOURCES: [&str; LANGUAGES.len()] = bundled!(
    "de", "en", "fr", "es", "it", "pt", "nl", "pl", "cs", "sv", "da", "nb", "fi", "hu", "ro", "el",
    "uk", "ru", "tr", "ja", "ko", "zh-CN", "zh-TW", "hi", "id", "vi", "th",
);

/// Dotted key → text.
type Catalog = HashMap<String, String>;

static CATALOGS: [OnceLock<Catalog>; LANGUAGES.len()] =
    [const { OnceLock::new() }; LANGUAGES.len()];

static CURRENT: AtomicUsize = AtomicUsize::new(ENGLISH);

/// A value for a `{{name}}` placeholder. A number named `count` also picks the plural form.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Str(String),
    Num(f64),
}

impl From<&str> for Arg {
    fn from(value: &str) -> Self {
        Self::Str(value.to_owned())
    }
}

impl From<String> for Arg {
    fn from(value: String) -> Self {
        Self::Str(value)
    }
}

impl From<&String> for Arg {
    fn from(value: &String) -> Self {
        Self::Str(value.clone())
    }
}

macro_rules! number_args {
    ($($number:ty),+) => {$(
        impl From<$number> for Arg {
            fn from(value: $number) -> Self {
                Self::Num(value as f64)
            }
        }
    )+};
}

number_args!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, f32, f64);

impl fmt::Display for Arg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Str(text) => f.write_str(text),
            // As JavaScript writes numbers (i18next inserts them unformatted): no "-0".
            Self::Num(value) if *value == 0.0 => f.write_str("0"),
            Self::Num(value) => write!(f, "{value}"),
        }
    }
}

/// The text of `key` in the current language.
///
/// ```ignore
/// tr!("app.retry");
/// tr!("common.songs", count = tracks.len());
/// ```
#[macro_export]
macro_rules! tr {
    ($key:expr $(,)?) => {
        $crate::i18n::t($key)
    };
    ($key:expr, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::t_with(
            $key,
            &[$((::core::stringify!($name), $crate::i18n::Arg::from($value))),+],
        )
    };
}

/// The code of the current language.
pub fn language() -> &'static str {
    LANGUAGES[current()].0
}

/// Switches the language. Takes a code of [`LANGUAGES`] or any BCP 47 tag; anything unsupported
/// (an old or damaged settings file) means English.
pub fn set_language(code: &str) {
    CURRENT.store(index_of(code), Ordering::Relaxed);
}

/// The text of `key` in the current language, else in English, else the key itself.
pub fn t(key: &str) -> String {
    text_at(current(), key, &[])
}

/// [`t`] with values for the placeholders.
pub fn t_with(key: &str, args: &[(&str, Arg)]) -> String {
    text_at(current(), key, args)
}

/// [`t_with`] in a given language, without switching to it.
pub fn translate(language: &str, key: &str, args: &[(&str, Arg)]) -> String {
    text_at(index_of(language), key, args)
}

/// The supported language for a BCP 47 tag ("pt-BR" → "pt", "zh-HK" → "zh-TW"), if there is one.
pub fn match_language(tag: &str) -> Option<&'static str> {
    let find = |wanted: &str| {
        LANGUAGES
            .iter()
            .map(|&(code, _)| code)
            .find(|code| code.eq_ignore_ascii_case(wanted))
    };
    if let Some(exact) = find(tag) {
        return Some(exact);
    }
    let lower = tag.to_ascii_lowercase();
    let mut parts = lower.split('-');
    match parts.next()? {
        "zh" => Some(
            if parts.any(|part| matches!(part, "tw" | "hk" | "mo" | "hant")) {
                "zh-TW"
            } else {
                "zh-CN"
            },
        ),
        "no" | "nn" => Some("nb"),
        base => find(base),
    }
}

/// The first supported language of a list of tags in order of preference, else English.
pub fn detect_from<'a>(tags: impl IntoIterator<Item = &'a str>) -> &'static str {
    tags.into_iter().find_map(match_language).unwrap_or("en")
}

/// The language Windows shows itself in, else English.
pub fn detect() -> &'static str {
    detect_from(system_languages().iter().map(String::as_str))
}

/// The preferred UI languages of the Windows user, most wanted first. This is what the WebView
/// reported as `navigator.languages`; std has no access to it, so kernel32 is asked directly.
#[cfg(windows)]
fn system_languages() -> Vec<String> {
    /// Names like "de-DE" instead of numeric ids.
    const MUI_LANGUAGE_NAME: u32 = 0x8;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserPreferredUILanguages(
            flags: u32,
            languages: *mut u32,
            buffer: *mut u16,
            length: *mut u32,
        ) -> i32;
    }

    let mut count = 0_u32;
    let mut length = 0_u32;
    // SAFETY: without a buffer (length 0) the call only writes the two counters.
    let sized = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            std::ptr::null_mut(),
            &mut length,
        )
    };
    if sized == 0 {
        return Vec::new();
    }
    let mut buffer = vec![0_u16; length as usize];
    // SAFETY: the buffer holds exactly `length` UTF-16 units, as announced to the call.
    let filled = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            buffer.as_mut_ptr(),
            &mut length,
        )
    };
    if filled == 0 {
        return Vec::new();
    }
    // The names are NUL-separated, with an extra NUL at the end.
    buffer
        .split(|&unit| unit == 0)
        .filter(|name| !name.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

/// Musify ships for Windows; elsewhere (tests on another system) there is nothing to ask.
#[cfg(not(windows))]
fn system_languages() -> Vec<String> {
    Vec::new()
}

fn current() -> usize {
    CURRENT.load(Ordering::Relaxed)
}

fn index_of(language: &str) -> usize {
    match_language(language)
        .and_then(|code| LANGUAGES.iter().position(|&(other, _)| other == code))
        .unwrap_or(ENGLISH)
}

fn catalog(index: usize) -> &'static Catalog {
    CATALOGS[index].get_or_init(|| {
        let mut catalog = Catalog::new();
        match serde_json::from_str::<Value>(SOURCES[index]) {
            Ok(tree) => flatten("", tree, &mut catalog),
            Err(error) => log::error!("language file {} is broken: {error}", LANGUAGES[index].0),
        }
        catalog
    })
}

fn flatten(prefix: &str, value: Value, out: &mut Catalog) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                let path = if prefix.is_empty() {
                    key
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(&path, value, out);
            }
        }
        Value::String(text) => {
            out.insert(prefix.to_owned(), text);
        }
        _ => {}
    }
}

/// The text of one language. With a count the order is i18next's: `_zero` for 0, the plural
/// category of the language, the bare key. `_other` comes last: i18next would jump to English
/// when a language has no `_many` for a million.
fn lookup(index: usize, key: &str, count: Option<f64>) -> Option<&'static str> {
    let catalog = catalog(index);
    let get = |key: &str| -> Option<&'static str> { catalog.get(key).map(String::as_str) };
    let Some(count) = count else {
        return get(key);
    };
    let form = |category: Category| get(&format!("{key}_{}", category.suffix()));
    let zero = if count == 0.0 {
        form(Category::Zero)
    } else {
        None
    };
    zero.or_else(|| form(plural::category(LANGUAGES[index].0, count)))
        .or_else(|| get(key))
        .or_else(|| form(Category::Other))
}

fn text_at(index: usize, key: &str, args: &[(&str, Arg)]) -> String {
    // A count given as text does not choose a plural form (as in i18next).
    let count = args.iter().find_map(|(name, arg)| match arg {
        Arg::Num(value) if *name == "count" => Some(*value),
        _ => None,
    });
    let found = lookup(index, key, count).or_else(|| {
        if index == ENGLISH {
            None
        } else {
            lookup(ENGLISH, key, count)
        }
    });
    match found {
        Some(text) => interpolate(text, args),
        None => key.to_owned(),
    }
}

/// Replaces `{{name}}` in one pass, so a value containing braces stays as it is. A placeholder
/// without a value is left standing.
fn interpolate(text: &str, args: &[(&str, Arg)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let Some(length) = rest[start + 2..].find("}}") else {
            break;
        };
        let end = start + 2 + length + 2;
        let wanted = rest[start + 2..start + 2 + length].trim();
        out.push_str(&rest[..start]);
        match args.iter().find(|(name, _)| *name == wanted) {
            // Writing to a String cannot fail.
            Some((_, arg)) => {
                let _ = write!(out, "{arg}");
            }
            None => out.push_str(&rest[start..end]),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;

    const PLURAL_SUFFIXES: [&str; 6] = ["_zero", "_one", "_two", "_few", "_many", "_other"];

    /// "trackCount_one" → "trackCount".
    fn base(key: &str) -> &str {
        PLURAL_SUFFIXES
            .iter()
            .find_map(|suffix| key.strip_suffix(*suffix))
            .unwrap_or(key)
    }

    fn placeholders(text: &str) -> BTreeSet<&str> {
        text.split("{{")
            .skip(1)
            .filter_map(|piece| piece.split_once("}}"))
            .map(|(name, _)| name.trim())
            .collect()
    }

    /// Plural keys grouped under their base.
    fn grouped(catalog: &Catalog) -> BTreeMap<&str, Vec<&str>> {
        let mut groups: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (key, text) in catalog {
            groups.entry(base(key)).or_default().push(text);
        }
        groups
    }

    fn english_plural_bases() -> BTreeSet<&'static str> {
        catalog(ENGLISH)
            .keys()
            .filter(|key| base(key) != key.as_str())
            .map(|key| base(key))
            .collect()
    }

    #[test]
    fn the_list_of_languages() {
        assert_eq!(LANGUAGES.len(), 27);
        assert_eq!(LANGUAGES[ENGLISH].0, "en");
        let codes: BTreeSet<&str> = LANGUAGES.iter().map(|&(code, _)| code).collect();
        assert_eq!(codes.len(), LANGUAGES.len());
        for (index, (code, _)) in LANGUAGES.iter().enumerate() {
            assert!(!catalog(index).is_empty(), "{code}");
        }
    }

    #[test]
    fn german_and_english_define_the_same_keys() {
        let german: BTreeSet<&String> = catalog(0).keys().collect();
        let english: BTreeSet<&String> = catalog(ENGLISH).keys().collect();
        assert_eq!(german, english);
    }

    #[test]
    fn every_language_has_every_text_with_the_same_placeholders() {
        let english = grouped(catalog(ENGLISH));
        let plural_bases = english_plural_bases();
        for (index, &(code, _)) in LANGUAGES.iter().enumerate() {
            let groups = grouped(catalog(index));
            assert_eq!(
                groups.keys().collect::<Vec<_>>(),
                english.keys().collect::<Vec<_>>(),
                "{code}"
            );
            for (key, texts) in &groups {
                let source = catalog(ENGLISH)
                    .get(&format!("{key}_other"))
                    .or_else(|| catalog(ENGLISH).get(*key))
                    .expect("an English text");
                let wanted = placeholders(source);
                for text in texts {
                    assert!(!text.trim().is_empty(), "{code}: {key}");
                    let got = placeholders(text);
                    for name in &wanted {
                        // A plural form may leave out {{count}} ("one song").
                        let optional = *name == "count" && plural_bases.contains(key);
                        assert!(optional || got.contains(name), "{code}: {key} needs {name}");
                    }
                    for name in &got {
                        assert!(wanted.contains(name), "{code}: {key} has unknown {name}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_language_has_the_plural_forms_it_needs() {
        for (index, &(code, _)) in LANGUAGES.iter().enumerate() {
            let samples = (0..=200_u16)
                .map(f64::from)
                .chain([1.5, 1_000_000.0])
                .map(|n| plural::category(code, n));
            let categories: BTreeSet<Category> = samples.collect();
            for key in english_plural_bases() {
                for category in &categories {
                    // "many" in French, Spanish, Italian and Portuguese is only for millions;
                    // "other" covers it.
                    if *category == Category::Many && ["fr", "es", "it", "pt"].contains(&code) {
                        continue;
                    }
                    let full = format!("{key}_{}", category.suffix());
                    assert!(catalog(index).contains_key(&full), "{code}: {full}");
                }
            }
        }
    }

    #[test]
    fn matches_browser_and_windows_tags() {
        for (tag, expected) in [
            ("de", Some("de")),
            ("DE-at", Some("de")),
            ("en-GB", Some("en")),
            ("pt-BR", Some("pt")),
            ("zh-cn", Some("zh-CN")),
            ("zh", Some("zh-CN")),
            ("zh-Hans-SG", Some("zh-CN")),
            ("zh-HK", Some("zh-TW")),
            ("zh-MO", Some("zh-TW")),
            ("zh-Hant-CN", Some("zh-TW")),
            ("nn-NO", Some("nb")),
            ("no", Some("nb")),
            ("ar-EG", None),
            ("", None),
        ] {
            assert_eq!(match_language(tag), expected, "{tag}");
        }
    }

    #[test]
    fn the_first_supported_language_wins() {
        assert_eq!(detect_from(["ar-EG", "nb-NO", "de-DE"]), "nb");
        assert_eq!(detect_from(["ar-EG"]), "en");
        assert_eq!(detect_from(std::iter::empty()), "en");
        // Whatever this computer is set to, it is one of ours.
        let detected = detect();
        assert!(LANGUAGES.iter().any(|&(code, _)| code == detected));
    }

    #[test]
    fn interpolates_like_i18next() {
        let args = [("name", Arg::from("{{n}}")), ("n", Arg::from(3))];
        assert_eq!(interpolate("{{name}} / {{ n }}", &args), "{{n}} / 3");
        assert_eq!(interpolate("{{other}} {{n}} {{", &args), "{{other}} 3 {{");
        assert_eq!(interpolate("plain", &[]), "plain");
    }

    #[test]
    fn writes_numbers_like_javascript() {
        assert_eq!(Arg::from(1234_usize).to_string(), "1234");
        assert_eq!(Arg::from(2.0).to_string(), "2");
        assert_eq!(Arg::from(0.5).to_string(), "0.5");
        assert_eq!(Arg::from(-0.0).to_string(), "0");
    }

    #[test]
    fn picks_the_plural_form_of_the_language() {
        let songs = |language: &str, count: u32| {
            translate(language, "common.songs", &[("count", Arg::from(count))])
        };
        assert_eq!(songs("en", 1), "1 song");
        assert_eq!(songs("en", 0), "0 songs");
        assert_eq!(songs("de", 2), "2 Songs");
        assert_eq!(songs("ru", 1), "1 песня");
        assert_eq!(songs("ru", 3), "3 песни");
        assert_eq!(songs("ru", 5), "5 песен");
        assert_eq!(songs("ru", 21), "21 песня");
        // A count given as text is only inserted.
        assert_eq!(
            translate("en", "common.songs", &[("count", Arg::from("1"))]),
            "common.songs"
        );
    }

    #[test]
    fn falls_back_to_english_and_then_to_the_key() {
        assert_eq!(translate("en", "app.retry", &[]), "Try again");
        assert_eq!(translate("xx", "app.retry", &[]), "Try again");
        assert_eq!(translate("de", "no.such.key", &[]), "no.such.key");
        // A branch of the tree is not a text.
        assert_eq!(translate("de", "app", &[]), "app");
    }

    #[test]
    fn the_macro_uses_the_current_language() {
        set_language("en");
        assert_eq!(language(), "en");
        assert_eq!(crate::tr!("app.retry"), "Try again");
        assert_eq!(crate::tr!("common.songs", count = 2_usize), "2 songs");
        assert_eq!(
            crate::tr!("app.connecting", server = "Home"),
            "Connecting to Home …"
        );
    }
}

//! CLDR cardinal plural rules of the 27 UI languages, written out by hand: they are short, and
//! the choice of a text must not depend on locale data being available.

/// The CLDR plural category of a number. It picks the `_one`, `_few`, … variant of a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Category {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

impl Category {
    /// The key suffix i18next uses, without the underscore.
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Zero => "zero",
            Self::One => "one",
            Self::Two => "two",
            Self::Few => "few",
            Self::Many => "many",
            Self::Other => "other",
        }
    }
}

/// The category of `n` in a language (a code of [`super::LANGUAGES`]); unknown codes count like
/// English.
pub fn category(language: &str, n: f64) -> Category {
    use Category::{Few, Many, One, Other};

    if !n.is_finite() {
        return Other;
    }
    // Like `Intl.PluralRules`: the sign does not matter and at most three fraction digits count.
    let n = (n.abs() * 1000.0).round() / 1000.0;
    // CLDR operands: `i` are the integer digits, `whole` means no visible fraction (v = 0).
    let whole = n.fract() == 0.0;
    let i = n.trunc() as u64;
    let (i10, i100) = (i % 10, i % 100);
    // Romance languages say "1 000 000 of songs", hence their own form for whole millions.
    let millions = whole && i != 0 && i.is_multiple_of(1_000_000);
    let one_if = |is_one: bool| if is_one { One } else { Other };

    match language {
        "ja" | "ko" | "zh-CN" | "zh-TW" | "id" | "vi" | "th" => Other,
        "da" => one_if(n == 1.0 || (!whole && i <= 1)),
        "nb" | "el" | "hu" | "tr" => one_if(n == 1.0),
        "hi" => one_if(i == 0 || n == 1.0),
        "es" | "it" | "fr" | "pt" if millions => Many,
        "es" => one_if(n == 1.0),
        "fr" | "pt" => one_if(i <= 1),
        "pl" => {
            if !whole {
                Other
            } else if i == 1 {
                One
            } else if (2..=4).contains(&i10) && !(12..=14).contains(&i100) {
                Few
            } else {
                Many
            }
        }
        "cs" => {
            if !whole {
                Many
            } else if i == 1 {
                One
            } else if (2..=4).contains(&i) {
                Few
            } else {
                Other
            }
        }
        "ro" => {
            if whole && i == 1 {
                One
            } else if !whole || n == 0.0 || (1..=19).contains(&i100) {
                Few
            } else {
                Other
            }
        }
        "ru" | "uk" => {
            if !whole {
                Other
            } else if i10 == 1 && i100 != 11 {
                One
            } else if (2..=4).contains(&i10) && !(12..=14).contains(&i100) {
                Few
            } else {
                Many
            }
        }
        // de, en, nl, sv, fi, it
        _ => one_if(whole && i == 1),
    }
}

#[cfg(test)]
mod tests {
    use super::Category::{Few, Many, One, Other};
    use super::*;

    #[track_caller]
    fn check(language: &str, cases: &[(f64, Category)]) {
        for &(n, expected) in cases {
            assert_eq!(category(language, n), expected, "{language}: {n}");
        }
    }

    #[test]
    fn germanic_and_similar() {
        for language in ["de", "en", "nl", "sv", "fi"] {
            check(
                language,
                &[(0.0, Other), (1.0, One), (2.0, Other), (1.5, Other)],
            );
        }
        for language in ["nb", "el", "hu", "tr"] {
            check(
                language,
                &[(0.0, Other), (1.0, One), (2.0, Other), (1.5, Other)],
            );
        }
        check(
            "da",
            &[
                (1.0, One),
                (0.5, One),
                (1.5, One),
                (2.5, Other),
                (0.0, Other),
            ],
        );
        check("hi", &[(0.0, One), (0.5, One), (1.0, One), (2.0, Other)]);
        // Not a number of anything.
        check("en", &[(f64::NAN, Other), (-1.0, One)]);
    }

    #[test]
    fn romance() {
        check(
            "es",
            &[(0.0, Other), (1.0, One), (2.0, Other), (1_000_000.0, Many)],
        );
        check(
            "it",
            &[(0.0, Other), (1.0, One), (21.0, Other), (2_000_000.0, Many)],
        );
        for language in ["fr", "pt"] {
            check(
                language,
                &[
                    (0.0, One),
                    (1.0, One),
                    (1.5, One),
                    (2.0, Other),
                    (1_000_000.0, Many),
                ],
            );
        }
        check(
            "ro",
            &[
                (0.0, Few),
                (1.0, One),
                (2.0, Few),
                (19.0, Few),
                (20.0, Other),
            ],
        );
        check("ro", &[(101.0, Few), (100.0, Other), (1.5, Few)]);
    }

    #[test]
    fn slavic() {
        for language in ["ru", "uk"] {
            check(
                language,
                &[
                    (0.0, Many),
                    (1.0, One),
                    (2.0, Few),
                    (4.0, Few),
                    (5.0, Many),
                    (11.0, Many),
                    (12.0, Many),
                    (21.0, One),
                    (22.0, Few),
                    (111.0, Many),
                    (1.5, Other),
                ],
            );
        }
        check(
            "pl",
            &[
                (0.0, Many),
                (1.0, One),
                (2.0, Few),
                (5.0, Many),
                (12.0, Many),
                (21.0, Many),
                (22.0, Few),
                (1.5, Other),
            ],
        );
        check(
            "cs",
            &[
                (0.0, Other),
                (1.0, One),
                (2.0, Few),
                (5.0, Other),
                (22.0, Other),
                (1.5, Many),
            ],
        );
    }

    #[test]
    fn languages_without_plurals() {
        for language in ["ja", "ko", "zh-CN", "zh-TW", "id", "vi", "th"] {
            check(language, &[(0.0, Other), (1.0, Other), (2.0, Other)]);
        }
    }

    /// The fixture comes from `Intl.PluralRules` (`scripts/export-intl.mjs`).
    #[test]
    fn every_language_counts_like_intl() {
        #[derive(serde::Deserialize)]
        struct Fixture {
            values: Vec<f64>,
            plurals: std::collections::BTreeMap<String, String>,
        }
        let fixture: Fixture =
            serde_json::from_str(include_str!("../../tests/fixtures/plurals.json")).unwrap();
        assert_eq!(fixture.plurals.len(), super::super::LANGUAGES.len());
        for (language, expected) in &fixture.plurals {
            for (&value, expected) in fixture.values.iter().zip(expected.split(' ')) {
                assert_eq!(
                    category(language, value).suffix(),
                    expected,
                    "{language}: {value}"
                );
            }
        }
    }
}

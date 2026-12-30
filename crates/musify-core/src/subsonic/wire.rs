//! Lenient reading of Subsonic / OpenSubsonic JSON (`f=json`).
//!
//! Everything except the envelope status is optional: servers differ in which fields they fill and in
//! how they write them (numbers as text, one object where a list is meant, extra elements of their
//! own). Values are therefore picked out one by one, and an odd one only affects itself.

use serde_json::Value;

/// A field as text. Ids and names that arrive as numbers are accepted.
pub(super) fn text(value: &Value, key: &str) -> Option<String> {
    match value.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Like `text`, but an empty field counts as missing.
pub(super) fn filled(value: &Value, key: &str) -> Option<String> {
    text(value, key).filter(|s| !s.is_empty())
}

pub(super) fn number(value: &Value, key: &str) -> Option<f64> {
    let number = match value.get(key)? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse().ok()?,
        _ => return None,
    };
    number.is_finite().then_some(number)
}

pub(super) fn integer(value: &Value, key: &str) -> Option<i64> {
    number(value, key).map(|n| n.round() as i64)
}

/// A whole number that cannot be negative.
pub(super) fn count<T: TryFrom<u64>>(value: &Value, key: &str) -> Option<T> {
    let number = number(value, key).filter(|n| *n >= 0.0)?;
    T::try_from(number.round() as u64).ok()
}

/// Whether a field is set: `true`, a non-zero number or a non-empty text such as a timestamp.
pub(super) fn flag(value: &Value, key: &str) -> bool {
    match value.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty() && !s.eq_ignore_ascii_case("false"),
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::Array(_) | Value::Object(_)) => true,
        Some(Value::Null) | None => false,
    }
}

/// The entries of a list field; a single value counts as a list of one.
pub(super) fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    match value.get(key) {
        Some(Value::Array(items)) => items,
        Some(Value::Null) | None => &[],
        Some(one) => std::slice::from_ref(one),
    }
}

/// The objects in a list field; anything else in there is left out.
pub(super) fn objects<'a>(
    value: &'a Value,
    key: &str,
) -> impl Iterator<Item = &'a Value> + use<'a> {
    list(value, key).iter().filter(|v| v.is_object())
}

/// A field holding one object.
pub(super) fn object<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|v| v.is_object())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn values_are_read_whatever_their_shape() {
        let value = json!({
            "id": 12, "year": "1999", "size": -1, "bad": "x", "on": "true", "off": "false",
            "one": {"a": 1}, "many": [{"a": 1}, "junk", {"a": 2}], "none": null,
        });
        assert_eq!(text(&value, "id").as_deref(), Some("12"));
        assert_eq!(count::<u32>(&value, "year"), Some(1999));
        assert_eq!(count::<u32>(&value, "size"), None);
        assert_eq!(number(&value, "bad"), None);
        assert!(flag(&value, "on") && !flag(&value, "off") && !flag(&value, "none"));
        assert_eq!(objects(&value, "one").count(), 1);
        assert_eq!(objects(&value, "many").count(), 2);
        assert_eq!(list(&value, "none").len(), 0);
        assert_eq!(list(&value, "missing").len(), 0);
    }
}

//! JSON as JavaScript holds it after parsing: object keys keep an order,
//! which [`serde_json::Value`] does not. It matters where VS Code turns
//! key order into rule order (file icon themes' CSS).

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use std::collections::HashMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Object),
}

/// An object's entries in JavaScript's property order: array-index keys
/// (`"0"`, `"42"`) ascending, then the others in insertion order. A repeated
/// key keeps its first position and its last value, as `obj[key] = value`
/// does in VS Code's JSON parser.
#[derive(Debug, Clone, Default)]
pub(crate) struct Object {
    entries: Vec<(String, Json)>,
    /// Position of each key in `entries`.
    index: HashMap<String, usize>,
}

impl PartialEq for Object {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

/// ECMAScript's array index: a canonical number below 2³² − 1.
pub(crate) fn array_index(key: &str) -> Option<u32> {
    let canonical =
        key == "0" || (!key.starts_with('0') && key.bytes().all(|b| b.is_ascii_digit()));
    if !canonical || key.is_empty() || key.len() > 10 {
        return None;
    }
    key.parse::<u64>()
        .ok()
        .filter(|&n| n < u64::from(u32::MAX))
        .map(|n| n as u32)
}

impl Object {
    fn from_entries(entries: Vec<(String, Json)>) -> Self {
        let mut object = Object::default();
        for (key, value) in entries {
            match object.index.get(&key) {
                Some(&at) => object.entries[at].1 = value,
                None => {
                    object.index.insert(key.clone(), object.entries.len());
                    object.entries.push((key, value));
                }
            }
        }
        object.reorder();
        object
    }

    fn reorder(&mut self) {
        // Stable: non-index keys keep their insertion order.
        self.entries.sort_by_key(|(key, _)| match array_index(key) {
            Some(index) => (0, index),
            None => (1, 0),
        });
        self.index = self
            .entries
            .iter()
            .enumerate()
            .map(|(at, (key, _))| (key.clone(), at))
            .collect();
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Json> {
        self.index.get(key).map(|&at| &self.entries[at].1)
    }

    /// `object[key] = value`.
    pub(crate) fn set(&mut self, key: &str, value: Json) {
        match self.index.get(key) {
            Some(&at) => self.entries[at].1 = value,
            None => {
                self.entries.push((key.to_string(), value));
                self.reorder();
            }
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Json)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v))
    }
}

impl Json {
    /// JavaScript truthiness.
    pub(crate) fn truthy(&self) -> bool {
        match self {
            Json::Null | Json::Bool(false) => false,
            Json::Number(n) => *n != 0.0 && !n.is_nan(),
            Json::String(s) => !s.is_empty(),
            _ => true,
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(object) => object.get(key),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }

    /// What `for (const key in value)` visits, with `value[key]`: an
    /// object's entries, an array's indices, a string's UTF-16 units (a
    /// lone surrogate, which Rust strings cannot hold, becomes U+FFFD);
    /// nothing for other values.
    pub(crate) fn entries(&self) -> Vec<(String, Json)> {
        match self {
            Json::Object(object) => object
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
            Json::Array(items) => items
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v.clone()))
                .collect(),
            Json::String(text) => text
                .encode_utf16()
                .enumerate()
                .map(|(i, unit)| {
                    let c = char::from_u32(u32::from(unit)).unwrap_or('\u{fffd}');
                    (i.to_string(), Json::String(c.to_string()))
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// JavaScript's `String(value)`, as when a value is used as a key.
    pub(crate) fn js_string(&self) -> String {
        match self {
            Json::Null => "null".to_string(),
            Json::Bool(flag) => flag.to_string(),
            Json::Number(n) => js_number(*n),
            Json::String(text) => text.clone(),
            // Array.prototype.join: null and undefined become "".
            Json::Array(items) => items
                .iter()
                .map(|item| match item {
                    Json::Null => String::new(),
                    other => other.js_string(),
                })
                .collect::<Vec<_>>()
                .join(","),
            Json::Object(_) => "[object Object]".to_string(),
        }
    }

    /// A short description for messages.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Json::Null => "null",
            Json::Bool(_) => "a boolean",
            Json::Number(_) => "a number",
            Json::String(_) => "a string",
            Json::Array(_) => "an array",
            Json::Object(_) => "an object",
        }
    }
}

/// JavaScript's `Number.prototype.toString()` for a finite number: the
/// shortest digits that round-trip (as Rust's), in exponent form outside
/// `[1e-6, 1e21)`.
pub(crate) fn js_number(n: f64) -> String {
    if n == 0.0 {
        return "0".to_string();
    }
    let magnitude = n.abs();
    if (1e-6..1e21).contains(&magnitude) {
        return format!("{n}");
    }
    // Rust writes `1e21` and `1.5e-7`; JavaScript `1e+21` and `1.5e-7`.
    let text = format!("{n:e}");
    match text.split_once('e') {
        Some((mantissa, exponent)) if !exponent.starts_with('-') => {
            format!("{mantissa}e+{exponent}")
        }
        _ => text,
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct JsonVisitor;

        impl<'de> Visitor<'de> for JsonVisitor {
            type Value = Json;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Json, E> {
                Ok(Json::Null)
            }
            fn visit_bool<E>(self, v: bool) -> Result<Json, E> {
                Ok(Json::Bool(v))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Json, E> {
                Ok(Json::Number(v as f64))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Json, E> {
                Ok(Json::Number(v as f64))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Json, E> {
                Ok(Json::Number(v))
            }
            fn visit_str<E>(self, v: &str) -> Result<Json, E> {
                Ok(Json::String(v.to_string()))
            }
            fn visit_string<E>(self, v: String) -> Result<Json, E> {
                Ok(Json::String(v))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element()? {
                    items.push(item);
                }
                Ok(Json::Array(items))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
                let mut entries = Vec::new();
                while let Some((key, value)) = map.next_entry::<String, Json>()? {
                    entries.push((key, value));
                }
                Ok(Json::Object(Object::from_entries(entries)))
            }
        }

        deserializer.deserialize_any(JsonVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Json {
        serde_json::from_str(text).unwrap()
    }

    fn keys(json: &Json) -> Vec<String> {
        json.entries().into_iter().map(|(k, _)| k).collect()
    }

    #[test]
    fn keys_follow_javascript_property_order() {
        // Integer-like keys first, ascending; then insertion order.
        let json = parse(
            r#"{ "b": 1, "10": 2, "a": 3, "2": 4, "01": 5, "-1": 6, "4294967295": 7, "4294967294": 8 }"#,
        );
        assert_eq!(
            keys(&json),
            ["2", "10", "4294967294", "b", "a", "01", "-1", "4294967295"]
        );
    }

    #[test]
    fn a_repeated_key_keeps_its_place_and_its_last_value() {
        let json = parse(r#"{ "a": 1, "b": 2, "a": 3 }"#);
        assert_eq!(keys(&json), ["a", "b"]);
        assert_eq!(json.get("a"), Some(&Json::Number(3.0)));
    }

    #[test]
    fn setting_a_key_appends_it_unless_it_exists() {
        let Json::Object(mut object) = parse(r#"{ "json": "x", "jsonc": false }"#) else {
            panic!()
        };
        object.set("jsonc", Json::String("y".into()));
        object.set("yaml", Json::Null);
        object.set("7", Json::Null);
        let keys: Vec<&str> = object.iter().map(|(k, _)| k).collect();
        assert_eq!(keys, ["7", "json", "jsonc", "yaml"]);
    }

    #[test]
    fn truthiness_is_javascripts() {
        for (text, truthy) in [
            ("0", false),
            ("\"\"", false),
            ("null", false),
            ("false", false),
            ("[]", true),
            ("{}", true),
            ("\"0\"", true),
            ("0.5", true),
        ] {
            assert_eq!(parse(text).truthy(), truthy, "{text}");
        }
    }

    #[test]
    fn for_in_walks_a_strings_utf16_units() {
        let entries = Json::String("a😀".into()).entries();
        let values: Vec<String> = entries
            .iter()
            .map(|(k, v)| format!("{k}={}", v.as_str().unwrap()))
            .collect();
        assert_eq!(values, ["0=a", "1=\u{fffd}", "2=\u{fffd}"]);
        assert!(Json::Number(3.0).entries().is_empty());
    }

    #[test]
    fn string_conversion_is_javascripts() {
        for (text, expected) in [
            ("1.5", "1.5"),
            ("5", "5"),
            ("-0.0", "0"),
            ("1e21", "1e+21"),
            ("1e20", "100000000000000000000"),
            ("0.000001", "0.000001"),
            ("1.5e-7", "1.5e-7"),
            ("[\"a\", null, 2]", "a,,2"),
            ("{}", "[object Object]"),
            ("true", "true"),
        ] {
            assert_eq!(parse(text).js_string(), expected, "{text}");
        }
    }
}

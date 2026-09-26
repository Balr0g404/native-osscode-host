//! The bits of JavaScript semantics VS Code's loaders rely on.

use serde_json::Value;

/// `Boolean(value)`.
pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `Boolean(value)` for an optional property (missing is `undefined`).
pub(crate) fn truthy_field(value: Option<&Value>) -> bool {
    value.is_some_and(truthy)
}

/// VS Code's `types.isObject`: a non-null object that is not an array.
pub(crate) fn is_object(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Object(_)))
}

/// `isFalsyOrWhitespace`: not a string, or only whitespace.
pub(crate) fn is_falsy_or_whitespace(value: Option<&Value>) -> bool {
    match value {
        Some(Value::String(text)) => text.trim().is_empty(),
        _ => true,
    }
}

/// `undefined`, or an array of strings (VS Code's `isUndefinedOrStringArray`,
/// `isStringArr`).
pub(crate) fn string_array(value: &Value) -> Option<Vec<String>> {
    value
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_string))
        .collect()
}

/// A short description of a JSON value for messages (`String(value)`-like).
pub(crate) fn describe(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_string(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn truthiness_follows_javascript() {
        for value in [json!(null), json!(false), json!(0), json!(""), json!(0.0)] {
            assert!(!truthy(&value), "{value}");
        }
        for value in [json!(true), json!(1), json!("0"), json!([]), json!({})] {
            assert!(truthy(&value), "{value}");
        }
    }
}

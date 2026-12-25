//! Small helpers for serde_json values, shared by several modules.

use serde_json::Value;

/// The string, or "" for anything that is not a string.
pub fn str_of(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// Python's truthiness: null, false, 0, "", [] and {} are false.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn truthiness_is_pythons() {
        for falsy in [json!(null), json!(false), json!(0), json!(0.0), json!(""), json!([]), json!({})] {
            assert!(!truthy(&falsy), "{falsy}");
        }
        for true_ in [json!(true), json!(1), json!(-0.5), json!("x"), json!([0]), json!({"a": null})] {
            assert!(truthy(&true_), "{true_}");
        }
    }

    #[test]
    fn str_of_is_empty_for_non_strings() {
        assert_eq!(str_of(&json!("a")), "a");
        assert_eq!(str_of(&json!(1)), "");
        assert_eq!(str_of(&json!(null)), "");
    }
}

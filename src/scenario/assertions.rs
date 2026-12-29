use serde_json::Value;

/// Assertion operators supported by scenario `assert` blocks (§9B).
/// Comparison is textual against the evaluated result's `result` string.
pub fn check(assertions: &serde_json::Map<String, Value>, actual: &str) -> Result<(), String> {
    for (op, expected) in assertions {
        let expected_str = match expected {
            Value::String(s) => s.clone(),
            Value::Null => "null".to_string(),
            other => other.to_string(),
        };
        let ok = match op.as_str() {
            "equals" => actual == expected_str,
            "notEquals" => actual != expected_str,
            "contains" => actual.contains(&expected_str),
            "exists" => !actual.is_empty(),
            other => return Err(format!("unsupported assertion '{other}'")),
        };
        if !ok {
            return Err(format!(
                "assertion failed: {op} {expected_str:?} (actual {actual:?})"
            ));
        }
    }
    Ok(())
}

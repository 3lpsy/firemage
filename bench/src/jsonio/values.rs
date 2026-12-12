use serde_json::{Map, Value};
use std::collections::BTreeSet;

pub fn is_unsigned(value: Option<&Value>) -> bool {
    value.and_then(Value::as_u64).is_some()
}

/// Whether an object holds exactly these keys, as the Python `set(value) == {...}` checks did.
pub fn is_keyed_by(object: &Map<String, Value>, expected: &[&str]) -> bool {
    let actual: BTreeSet<&str> = object.keys().map(String::as_str).collect();
    let expected: BTreeSet<&str> = expected.iter().copied().collect();
    actual == expected
}

pub fn into_object(value: Value) -> crate::error::Outcome<Map<String, Value>> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(crate::error::Failure::failed(
            "benchmark report must be an object",
        )),
    }
}

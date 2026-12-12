use super::snapshot::{Options, Snapshot, snapshot};
use crate::error::{Failure, Outcome};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

fn short(value: &str, maximum: usize) -> String {
    if value.chars().count() <= maximum {
        return value.to_owned();
    }
    value.chars().take(maximum).collect::<String>() + "..."
}

fn metadata(field: &str, value: Option<&Value>) -> Value {
    match value {
        None | Some(Value::Null) => Value::Null,
        Some(Value::Number(number))
            if field == "mode"
                && let Some(mode) = number.as_u64() =>
        {
            json!(format!("{mode:04o}"))
        }
        Some(value @ (Value::Number(_) | Value::Bool(_))) => value.clone(),
        Some(Value::String(text)) => json!(short(text, 256)),
        Some(other) => json!(short(
            &serde_json::to_string(other).unwrap_or_default(),
            256
        )),
    }
}

/// A bounded description of how two snapshots differ, kept under about 3.5 KiB.
pub fn mismatch(expected: &Snapshot, actual: &Snapshot) -> Value {
    let expected_keys: BTreeSet<&String> = expected.keys().collect();
    let actual_keys: BTreeSet<&String> = actual.keys().collect();
    let absent: Vec<&&String> = expected_keys.difference(&actual_keys).collect();
    let extra: Vec<&&String> = actual_keys.difference(&expected_keys).collect();
    let changed: Vec<&&String> = expected_keys
        .intersection(&actual_keys)
        .filter(|name| expected[**name] != actual[**name])
        .collect();
    let names = |list: &[&&String]| -> Vec<String> {
        list.iter().take(5).map(|name| short(name, 128)).collect()
    };
    let mut result = json!({"missing": names(&absent), "extra": names(&extra), "changed": names(&changed),
        "counts": {"missing": absent.len(), "extra": extra.len(), "changed": changed.len()}, "differences": []});
    let mut differences = Vec::new();
    let base_bytes = result.to_string().len();
    let mut detail_bytes = 0;
    for name in changed.iter().take(3) {
        let (before_record, after_record) = (&expected[**name], &actual[**name]);
        let fields: BTreeSet<&String> = before_record
            .as_object()
            .into_iter()
            .flat_map(|map| map.keys())
            .chain(
                after_record
                    .as_object()
                    .into_iter()
                    .flat_map(|map| map.keys()),
            )
            .collect();
        for field in fields {
            let (before, after) = (before_record.get(field), after_record.get(field));
            if before == after {
                continue;
            }
            let difference = json!({"path": short(name, 128), "field": field,
                "expected": metadata(field, before), "actual": metadata(field, after)});
            detail_bytes += difference.to_string().len() + usize::from(!differences.is_empty());
            if base_bytes + detail_bytes > 3500 {
                result["differences"] = Value::Array(differences);
                result["details_truncated"] = json!(true);
                return result;
            }
            differences.push(difference);
        }
    }
    result["differences"] = Value::Array(differences);
    result
}

/// Fails with a bounded mismatch when a tree differs from its expected snapshot.
pub fn verify(root: &Path, expected: &Snapshot, options: &Options) -> Outcome<()> {
    let actual = snapshot(root, options)?;
    if &actual != expected {
        return Err(Failure::failed(format!(
            "independent filesystem oracle: {}",
            mismatch(expected, &actual)
        )));
    }
    Ok(())
}

pub fn verify_roots(expected: &Snapshot, roots: &[&Path], options: &Options) -> Outcome<()> {
    roots
        .iter()
        .try_for_each(|root| verify(root, expected, options))
}

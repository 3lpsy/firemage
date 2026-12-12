//! Tracked TOML keeps every `rum` table off, at any depth and in any TOML spelling.
use toml::{Table, Value};

const VALUES: &[&str] = &["organization", "client_token", "site"];

/// Every tracked TOML file but Cargo manifests, templates such as `x.toml.example` included.
pub fn is_scanned_toml(path: &str) -> bool {
    (path.ends_with(".toml") || path.ends_with(".toml.example")) && !path.ends_with("Cargo.toml")
}

/// Dotted paths of `rum` tables that turn RUM on or carry a value; an unparsable file is refused.
pub fn offending_tables(text: &str) -> Result<Vec<String>, String> {
    let document: Table = text
        .parse()
        .map_err(|error| format!("invalid TOML: {error}"))?;
    let mut found = Vec::new();
    visit_table(&document, &mut Vec::new(), &mut found);
    Ok(found)
}

fn visit_table(table: &Table, path: &mut Vec<String>, found: &mut Vec<String>) {
    for (key, value) in table {
        path.push(key.clone());
        if let (true, Value::Table(rum)) = (key == "rum", value)
            && is_on_or_valued(rum)
        {
            found.push(path.join("."));
        }
        visit(value, path, found);
        path.pop();
    }
}

fn visit(value: &Value, path: &mut Vec<String>, found: &mut Vec<String>) {
    match value {
        Value::Table(table) => visit_table(table, path, found),
        Value::Array(items) => items.iter().for_each(|item| visit(item, path, found)),
        _ => {}
    }
}

/// Anything but an explicit `false` turns RUM on; any truthy value is a carried setting.
fn is_on_or_valued(table: &Table) -> bool {
    table
        .get("enabled")
        .is_some_and(|v| v != &Value::Boolean(false))
        || VALUES
            .iter()
            .any(|key| table.get(*key).is_some_and(is_truthy))
}

fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Boolean(flag) => *flag,
        Value::Integer(number) => *number != 0,
        Value::Float(number) => *number != 0.0,
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Table(fields) => !fields.is_empty(),
        Value::Datetime(_) => true,
    }
}

use serde_json::{Value, json};
use toml_edit::{DocumentMut, Item, Table};

/// Read a draft without replacing its original bytes, including invalid TOML on failure.
pub fn server(source: &str) -> Result<Value, String> {
    let document: toml::Value = toml::from_str(source).map_err(|error| error.to_string())?;
    let value = serde_json::to_value(document).map_err(|error| error.to_string())?;
    Ok(value.get("server").cloned().unwrap_or_else(|| json!({})))
}

/// Change one server field while preserving unrelated fields, comments and the client section.
pub fn set(source: &str, field: &str, value: Option<Value>) -> Result<String, String> {
    let mut document: DocumentMut = source
        .parse()
        .map_err(|error: toml_edit::TomlError| error.to_string())?;
    if !document.contains_key("server") {
        document["server"] = Item::Table(Table::new());
    }
    let fields = document["server"]
        .as_table_like_mut()
        .ok_or("server must be a table")?;
    if let Some(mut value) = value {
        remove_nulls(&mut value);
        let mut wrapped = toml_edit::ser::to_document(&json!({"value": value}))
            .map_err(|error| error.to_string())?;
        let mut item = wrapped
            .as_table_mut()
            .remove("value")
            .ok_or("invalid field value")?;
        if let (Some(previous), Some(next)) = (
            fields.get(field).and_then(Item::as_value),
            item.as_value_mut(),
        ) {
            *next.decor_mut() = previous.decor().clone();
        }
        fields.insert(field, item);
    } else {
        fields.remove(field);
    }
    Ok(document.to_string())
}

fn remove_nulls(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.retain(|_, value| !value.is_null());
            fields.values_mut().for_each(remove_nulls);
        }
        Value::Array(items) => items.iter_mut().for_each(remove_nulls),
        _ => {}
    }
}

#[cfg(test)]
#[path = "tests/draft_tests.rs"]
mod tests;

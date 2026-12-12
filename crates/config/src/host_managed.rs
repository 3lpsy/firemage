use crate::FieldAccess;

/// Copies every host-managed server field and the `client` table from `original` into `next`;
/// a field the file lacks is removed, so the edit cannot add one either.
pub(crate) fn keep(next: &mut toml::Value, original: &toml::Value) -> anyhow::Result<()> {
    let next = next
        .as_table_mut()
        .ok_or_else(|| firemage_errors::invalid!("invalid configuration TOML"))?;
    copy(next, original.as_table(), "client");
    let empty = toml::Table::new();
    let current = original
        .get("server")
        .and_then(toml::Value::as_table)
        .unwrap_or(&empty);
    let server = next
        .entry("server")
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .ok_or_else(|| firemage_errors::invalid!("server must be a table"))?;
    let keys: Vec<String> = server.keys().chain(current.keys()).cloned().collect();
    for key in keys {
        // An unknown field is left for the edit's own validation to refuse.
        if crate::server_field(&key).is_ok_and(|field| field.access == FieldAccess::Locked) {
            copy(server, Some(current), &key);
        }
    }
    // The updater is editable but its signing key is not.
    if let Some(updater) = server
        .get_mut("updater")
        .and_then(toml::Value::as_table_mut)
    {
        let kept = current.get("updater").and_then(toml::Value::as_table);
        copy(updater, kept, "public_key");
    }
    Ok(())
}

fn copy(target: &mut toml::Table, source: Option<&toml::Table>, key: &str) {
    match source.and_then(|table| table.get(key)) {
        Some(value) => {
            target.insert(key.to_owned(), value.clone());
        }
        None => {
            target.remove(key);
        }
    }
}

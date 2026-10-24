/// What the configuration view shows instead of a secret; an edit that keeps it keeps the value.
pub(crate) const REDACTED: &str = "<redacted>";

fn is_secret(key: &str) -> bool {
    matches!(
        key,
        "oidc_client_secret" | "authtoken" | "apitoken" | "username" | "password"
    )
}

/// Replaces every secret value in a TOML document, at any depth, with `REDACTED`.
pub(crate) fn redact(value: &mut toml::Value) {
    if let Some(table) = value.as_table_mut() {
        for (key, value) in table {
            if is_secret(key) {
                *value = REDACTED.into();
            } else {
                redact(value);
            }
        }
    }
}

/// Restores each secret that `next` still shows as `REDACTED` from `original`.
pub(crate) fn preserve(next: &mut toml::Value, original: &toml::Value) -> anyhow::Result<()> {
    if let Some(table) = next.as_table_mut() {
        for (key, value) in table {
            if is_secret(key) && value.as_str() == Some(REDACTED) {
                *value = original
                    .get(key)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("redacted field has no existing value"))?;
            } else if value.is_table() {
                preserve(
                    value,
                    original
                        .get(key)
                        .unwrap_or(&toml::Value::Table(Default::default())),
                )?;
            }
        }
    }
    Ok(())
}

/// Redacts effective settings without serializing secret values into UI metadata.
pub(crate) fn redact_json(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(table) => {
            for (key, value) in table {
                if is_secret(key) && !value.is_null() {
                    *value = REDACTED.into();
                } else {
                    redact_json(value);
                }
            }
        }
        serde_json::Value::Array(values) => values.iter_mut().for_each(redact_json),
        _ => {}
    }
}

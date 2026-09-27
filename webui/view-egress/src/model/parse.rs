use super::string;
use serde_json::{Value, json};

pub(super) fn port(value: &str, label: &str) -> Result<u16, String> {
    value
        .parse::<u16>()
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| format!("{label} must be between 1 and 65535."))
}

pub(super) fn list(value: &Value, key: &str) -> Value {
    json!(
        string(value, key)
            .split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
    )
}

/// Empty means the proxy default; anything else must sit in the accepted range.
pub(super) fn timeout(value: &str) -> Result<Option<u32>, String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let range = firemage_wire::UPSTREAM_TIMEOUT_SECS;
    value
        .parse::<u32>()
        .ok()
        .filter(|secs| range.contains(secs))
        .map(Some)
        .ok_or_else(|| {
            format!(
                "Upstream timeout must be between {} and {} seconds.",
                range.start(),
                range.end()
            )
        })
}

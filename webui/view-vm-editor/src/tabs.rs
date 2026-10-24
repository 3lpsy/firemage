use serde_json::Value;

pub fn parse(text: &str) -> Result<Value, String> {
    let spec: firemage_wire::VmSpec = toml::from_str(text).map_err(|error| error.to_string())?;
    serde_json::to_value(spec).map_err(|error| error.to_string())
}

/// Unedited generated TOML returns to the original fields, including unfinished input.
pub fn guided_value(text: &str, generated: &str) -> Result<Option<Value>, String> {
    if text == generated {
        Ok(None)
    } else {
        parse(text).map(Some)
    }
}

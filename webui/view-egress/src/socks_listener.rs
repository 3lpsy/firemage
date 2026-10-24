use serde_json::{Value, json};

pub fn validate_listener(value: &Value) -> Result<Value, String> {
    if value.is_null() {
        return Ok(Value::Null);
    }
    let mut value = value.clone();
    let number = |value: &Value| {
        value
            .as_u64()
            .or_else(|| value.as_str()?.parse().ok())
            .ok_or_else(|| "SOCKS limits and port must be positive whole numbers.".to_owned())
    };
    value["port"] = json!(number(&value["port"])?);
    if let Some(limits) = value["limits"].as_object_mut() {
        for field in limits.values_mut() {
            *field = json!(number(field)?);
        }
    }
    let listener: firemage_wire::SocksListener =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    listener.validate().map_err(|error| error.to_string())?;
    Ok(value)
}

use crate::ApiError;
use serde_json::Value;

pub(crate) fn decode(
    status: u16,
    text: &str,
    path: &str,
    generation: u64,
    notify_expired: impl FnOnce(),
) -> Result<Value, ApiError> {
    if !crate::session::is_current(generation) {
        return Err(ApiError::local("Session changed; retry the request"));
    }
    let decoded = serde_json::from_str::<Value>(text);
    let value = decoded.as_ref().unwrap_or(&Value::Null);
    if status == 401 && path != "/v1/browser/login" {
        notify_expired();
    }
    if !(200..300).contains(&status) {
        let reason = value["error"]
            .as_str()
            .or(value["message"].as_str())
            .unwrap_or("Request failed");
        return Err(ApiError::http(status, reason));
    }
    if status == 204 && text.trim().is_empty() {
        return Ok(Value::Null);
    }
    decoded.map_err(|_| ApiError::local("Server returned invalid JSON"))
}

#[cfg(test)]
#[path = "tests/response_tests.rs"]
mod tests;

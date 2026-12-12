use serde_json::Value;

/// History line for a Job's `keep_latest`; `None` when every run is kept.
pub fn policy_text(spec: &Value) -> Option<String> {
    match spec["keep_latest"].as_u64()? {
        1 => Some("Keeps the latest finished run.".into()),
        keep => Some(format!("Keeps the latest {keep} finished runs.")),
    }
}

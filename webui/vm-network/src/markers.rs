use serde_json::Value;

/// Marker row text from `detail.kind`; unknown kinds fall back to the kind itself.
pub fn label(detail: &Value) -> String {
    let count = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| detail[key].as_u64())
            .unwrap_or_default()
    };
    match detail["kind"].as_str().unwrap_or_default() {
        "boot" => "Boot".into(),
        "stop" => "Stop".into(),
        "row-cap" => "Row cap reached".into(),
        "nflog-unavailable" => "Denied traffic logging unavailable".into(),
        "sampling" => format!("Sampling 1/{}", count(&["ratio", "rate", "n"]).max(1)),
        "dropped" => format!("Dropped {} events", count(&["n", "count", "dropped"])),
        "" => "Marker".into(),
        other => other.replace('-', " "),
    }
}

/// Boot and Stop mark run boundaries and read slightly stronger than capacity markers.
pub fn is_boundary(detail: &Value) -> bool {
    matches!(detail["kind"].as_str(), Some("boot" | "stop"))
}

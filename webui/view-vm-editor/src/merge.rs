use serde_json::{Map, Value};

/// Replace guided fields while retaining settings edited elsewhere.
pub fn merge_guided(base: &Value, generated: Value) -> Value {
    let mut result = base.as_object().cloned().unwrap_or_default();
    for key in [
        "name",
        "description",
        "vcpus",
        "memory_mib",
        "boot_args",
        "userdata",
        "userdata_asset",
        "userdata_asset_refresh",
        "network",
        "socket",
        "kernel",
        "rootfs",
        "security",
        "kind",
        "keep_latest",
        "workload",
        "terminal",
        "web_terminal",
        "metadata",
        "monitoring",
    ] {
        // The form edits only the command; `tty` and `tty_serial` stay as the TOML set them.
        if key == "workload" {
            merge_workload(&mut result, generated.get(key));
            continue;
        }
        let Some(next) = generated.get(key) else {
            if matches!(key, "kernel" | "rootfs") && generated.get("socket").is_some() {
                continue;
            }
            result.remove(key);
            continue;
        };
        // Field-wise merges keep settings the guided form does not show, such as session limits.
        if matches!(key, "rootfs" | "security" | "web_terminal")
            && (key != "rootfs"
                || result.get(key).and_then(|value| value.get("kind")) == next.get("kind"))
            && let Some(previous) = result.get_mut(key).and_then(Value::as_object_mut)
            && let Some(fields) = next.as_object()
        {
            // The form owns these, so leaving them empty removes them.
            let owned: &[&str] = match key {
                "rootfs" => &["registry"],
                "web_terminal" => &["user", "sessions"],
                _ => &[],
            };
            for field in owned {
                previous.remove(*field);
            }
            for (field, value) in fields {
                previous.insert(field.clone(), value.clone());
            }
        } else {
            result.insert(key.into(), next.clone());
        }
    }
    Value::Object(result)
}

// Replaces or clears only `command`, and drops a workload left empty.
fn merge_workload(fields: &mut Map<String, Value>, next: Option<&Value>) {
    let mut workload = match fields.remove("workload") {
        Some(Value::Object(previous)) => previous,
        _ => serde_json::Map::new(),
    };
    workload.remove("command");
    if let Some(command) = next.and_then(|next| next.get("command")) {
        workload.insert("command".into(), command.clone());
    }
    if !workload.is_empty() {
        fields.insert("workload".into(), Value::Object(workload));
    }
}

use serde_json::{Value, json};

/// Replace guided fields while retaining settings edited elsewhere.
pub fn merge_guided(base: &Value, generated: Value) -> Value {
    let mut result = if base.is_object() {
        base.clone()
    } else {
        json!({})
    };
    for key in [
        "name",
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
            result.as_object_mut().unwrap().remove(key);
            continue;
        };
        // Field-wise merges keep settings the guided form does not show, such as session limits.
        if matches!(key, "rootfs" | "security" | "web_terminal")
            && result[key].is_object()
            && (key != "rootfs" || result[key]["kind"] == next["kind"])
        {
            let previous = result[key].as_object_mut().unwrap();
            // The form owns these, so leaving them empty removes them.
            let owned: &[&str] = match key {
                "rootfs" => &["registry"],
                "web_terminal" => &["user", "sessions"],
                _ => &[],
            };
            for field in owned {
                previous.remove(*field);
            }
            for (field, value) in next.as_object().unwrap() {
                previous.insert(field.clone(), value.clone());
            }
        } else {
            result[key] = next.clone();
        }
    }
    result
}

// Replaces or clears only `command`, and drops a workload left empty.
fn merge_workload(result: &mut Value, next: Option<&Value>) {
    let fields = result.as_object_mut().unwrap();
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

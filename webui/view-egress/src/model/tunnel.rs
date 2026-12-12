use super::{list, port, string};
use serde_json::{Value, json};

pub fn is_unix(value: &Value) -> bool {
    value["_destination"].as_str().map_or_else(
        || value["target_unix"].is_string(),
        |destination| destination == "unix",
    )
}

pub fn set_destination(value: &mut Value, unix: bool) {
    // Saved Unix tunnels omit network routing; a newly selected TCP destination starts Direct.
    if !unix && is_unix(value) && value["connection"].is_null() && value["upstream"].is_null() {
        value["connection"] = json!({"route":{"mode":"direct"},"dns":"server"});
    }
    value["_destination"] = json!(if unix { "unix" } else { "tcp" });
    if !unix && value["target_port"].is_null() {
        value["target_port"] = json!(5432);
    }
}

pub fn destination_label(value: &Value) -> String {
    if is_unix(value) {
        format!("Host socket: {}", string(value, "target_unix"))
    } else {
        format!(
            "{}:{}",
            firemage_webui_provider_api::authority_host(&string(value, "target_host")),
            string(value, "target_port")
        )
    }
}

pub(super) fn serialize(value: &Value) -> Result<Value, String> {
    let mut tunnel = value
        .as_object()
        .cloned()
        .ok_or("Tunnel must be an object")?;
    if string(value, "name").trim().is_empty() {
        return Err("Every TCP tunnel needs a name.".into());
    }
    tunnel.insert("name".into(), json!(string(value, "name").trim()));
    let listen_port = port(&string(value, "listen_port"), "Guest-facing TCP port")?;
    if listen_port < 1024 {
        return Err("Guest-facing TCP ports must be between 1024 and 65535.".into());
    }
    tunnel.insert("listen_port".into(), json!(listen_port));
    if is_unix(value) {
        let name = string(value, "target_unix");
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return Err("Choose a host Unix socket grant.".into());
        }
        for key in [
            "target_host",
            "target_port",
            "allowed_ips",
            "upstream",
            "connection",
        ] {
            tunnel.remove(key);
        }
    } else {
        if string(value, "target_host").trim().is_empty() {
            return Err("Every TCP destination needs a host.".into());
        }
        tunnel.insert(
            "target_host".into(),
            json!(string(value, "target_host").trim()),
        );
        tunnel.insert(
            "target_port".into(),
            json!(port(&string(value, "target_port"), "Destination TCP port")?),
        );
        tunnel.insert("allowed_ips".into(), list(value, "allowed_ips"));
        tunnel.remove("target_unix");
    }
    tunnel.remove("_destination");
    Ok(Value::Object(tunnel))
}

use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Status, size};
use firemage_webui_provider_api::{text, timestamp};
use serde_json::{Value, json};

/// Event timestamps are milliseconds; the shared formatter takes seconds.
pub fn when(event: &Value) -> String {
    timestamp(&json!(event["at"].as_i64().unwrap_or(0) / 1000))
}
fn bytes(event: &Value, key: &str) -> String {
    size(event[key].as_u64().unwrap_or(0))
}
fn endpoint(event: &Value, host: &str, port: &str) -> String {
    match (event[host].as_str(), event[port].as_u64()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_owned(),
        _ => String::new(),
    }
}

pub fn flow(event: &Value) -> Element {
    let id = event["id"].as_i64().unwrap_or_default();
    let guess = text(&event["detail"], "proto_guess");
    rsx! {
        tr { key: "{id}",
            td { class: "mono", "{when(event)}" }
            td { class: "mono", "{text(event, \"proto\").to_uppercase()}" }
            td { class: "mono", "{endpoint(event, \"src\", \"src_port\")}" }
            td { class: "mono", "{text(event, \"dst\")}" }
            td { class: "mono", if let Some(port) = event["dst_port"].as_u64() { "{port}" } }
            td { "{text(event, \"host\")}" if !guess.is_empty() { span { class: "faint", " {guess}" } } }
            td { class: "num", "{bytes(event, \"bytes_in\")}" }
            td { class: "num", "{bytes(event, \"bytes_out\")}" }
            td { Status { value: text(event, "verdict") } }
            td { class: "mono", "{event[\"rule\"].as_str().or(event[\"reason\"].as_str()).unwrap_or_default()}" }
        }
    }
}

pub fn http(event: &Value, open: bool, ontoggle: EventHandler<MouseEvent>) -> Element {
    let id = event["id"].as_i64().unwrap_or_default();
    let total = event["bytes_in"].as_u64().unwrap_or(0) + event["bytes_out"].as_u64().unwrap_or(0);
    let denied = event["verdict"] != "allowed";
    rsx! {
        tr { key: "{id}", class: if open { "expanded" } else { "" },
            td { class: "expander",
                button { class: "icon-button", r#type: "button", title: "Toggle request details",
                    "aria-label": "Toggle request {id} details", "aria-expanded": "{open}",
                    onclick: ontoggle, Icon { name: "chevron-right", size: 16 } }
            }
            td { class: "mono", "{when(event)}" }
            td { class: "mono", "{text(event, \"method\")}" }
            td { "{endpoint(event, \"host\", \"dst_port\")}" }
            td { class: "mono path", "{text(event, \"path\")}" }
            td { class: "mono", if let Some(status) = event["status"].as_u64() { "{status}" } else if denied { Status { value: text(event, "verdict") } } }
            td { class: "mono", "{text(event, \"rule\")}" if let Some(reason) = event["reason"].as_str() { span { class: "reason", "{reason}" } } }
            td { class: "num", "{size(total)}" }
            td { class: "num", if let Some(duration) = event["duration_ms"].as_u64() { "{duration} ms" } }
        }
    }
}

/// Facts and the redacted request headers of an expanded proxy row.
pub fn http_detail(event: &Value) -> Element {
    let headers: Vec<(String, String)> = event["headers"]
        .as_object()
        .map(|map| {
            map.iter()
                .map(|(key, value)| (key.clone(), value.as_str().unwrap_or_default().to_owned()))
                .collect()
        })
        .unwrap_or_default();
    rsx! {
        div { class: "detail-grid",
            dl { class: "key-values compact",
                dt { "Verdict" } dd { Status { value: text(event, "verdict") } }
                dt { "Destination" } dd { class: "mono", "{endpoint(event, \"dst\", \"dst_port\")}" }
                dt { "Bytes in / out" } dd { "{bytes(event, \"bytes_in\")} / {bytes(event, \"bytes_out\")}" }
                if let Some(reason) = event["reason"].as_str() { dt { "Reason" } dd { "{reason}" } }
            }
            if headers.is_empty() { p { class: "muted small", "No request headers recorded." } }
            else {
                pre { class: "headers",
                    for (key, value) in headers {
                        span { key: "{key}", class: if value == "<redacted>" { "redacted" } else { "" }, "{key}: {value}\n" }
                    }
                }
            }
        }
    }
}

pub fn tunnel(event: &Value) -> Element {
    let id = event["id"].as_i64().unwrap_or_default();
    let target = event["detail"]["target"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| endpoint(event, "host", "dst_port"));
    let closed = event["duration_ms"].as_u64().map(|duration| {
        timestamp(&json!(
            (event["at"].as_i64().unwrap_or(0) + duration as i64) / 1000
        ))
    });
    rsx! {
        tr { key: "{id}",
            td { class: "mono", "{text(&event[\"detail\"], \"name\")}" }
            td { class: "mono", "{target}" }
            td { class: "mono", "{when(event)}" }
            td { class: "mono", if let Some(closed) = closed { "{closed}" } else { span { class: "faint", "Open" } } }
            td { class: "num", "{bytes(event, \"bytes_in\")}" }
            td { class: "num", "{bytes(event, \"bytes_out\")}" }
        }
    }
}

pub fn dns(event: &Value) -> Element {
    let id = event["id"].as_i64().unwrap_or_default();
    let answers = event["detail"]["answers"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    rsx! {
        tr { key: "{id}",
            td { class: "mono", "{when(event)}" }
            td { "{text(event, \"host\")}" }
            td { class: "mono", "{text(&event[\"detail\"], \"qtype\")}" }
            td { class: "mono", "{text(&event[\"detail\"], \"rcode\")}" }
            td { class: "mono", "{answers}" }
            td { Status { value: text(event, "verdict") } }
        }
    }
}

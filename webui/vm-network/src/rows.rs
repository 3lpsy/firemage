use crate::websocket;
use dioxus::prelude::*;
use firemage_webui_component_controls::{RowDisclosure, Status, size};
use firemage_webui_provider_api::{text, timestamp};
use serde_json::{Value, json};

/// Event timestamps are milliseconds; the shared formatter takes seconds.
pub fn when(event: &Value) -> String {
    timestamp(&json!(event["at"].as_i64().unwrap_or(0) / 1000))
}
/// Time of day (UTC) of an event; marker rows and the cell `title` keep the full date.
pub fn when_time(event: &Value) -> String {
    time_of_day(event["at"].as_i64().unwrap_or(0) / 1000)
}
pub fn time_of_day(seconds: i64) -> String {
    let day = seconds.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", day / 3600, day % 3600 / 60, day % 60)
}
fn bytes(event: &Value, key: &str) -> String {
    size(event[key].as_u64().unwrap_or(0))
}
fn endpoint(event: &Value, host: &str, port: &str) -> String {
    match (event[host].as_str(), event[port].as_u64()) {
        (Some(host), Some(port)) => format!(
            "{}:{port}",
            firemage_webui_provider_api::authority_host(host)
        ),
        (Some(host), None) => host.to_owned(),
        _ => String::new(),
    }
}

pub fn flow(event: &Value) -> Element {
    let id = event["id"].as_i64().unwrap_or_default();
    let guess = text(&event["detail"], "proto_guess");
    rsx! {
        tr { key: "{id}",
            td { class: "mono", title: "{when(event)}", "{when_time(event)}" }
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
    let denied = event["verdict"] != "allowed";
    rsx! {
        tr { key: "{id}", class: if open { "expanded" } else { "" },
            td { class: "mono", title: "{when(event)}", "{when_time(event)}" }
            td { if websocket::is_websocket(event) { "WebSocket" } else { "HTTP" }
                span { class: "net-ws-state mono", "{text(event, \"method\")}" }
            }
            td { class: "path", "{endpoint(event, \"host\", \"dst_port\")}"
                span { class: "net-ws-state mono", "{text(event, \"path\")}" }
            }
            td { class: "mono", if let Some(status) = event["status"].as_u64() { "{status}" } else if denied { Status { value: text(event, "verdict") } }
                if !websocket::state(event).is_empty() { span { class: if websocket::state(event) == "Open" { "net-ws-state net-ws-open" } else { "net-ws-state" }, "{websocket::state(event)}" } }
                if let Some(reason) = event["reason"].as_str() { span { class: "net-ws-state", "{reason}" } }
            }


            td { class: "num", "{bytes(event, \"bytes_out\")} / {bytes(event, \"bytes_in\")}" }
            td { class: "num", "{websocket::duration(event)}" }
            td { class: "expander vm-row-chevron",
                RowDisclosure { open, label: "Toggle request {id} details", onclick: ontoggle }
            }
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
                if websocket::is_websocket(event) { {websocket::facts(event)} }
                else {
                    dt { "Request" } dd { "{text(event, \"method\")}" }
                    dt { "Rule" } dd { "{text(event, \"rule\")}" }
                }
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
        if websocket::is_websocket(event) {
            p { class: "small muted net-ws-note", "WebSocket messages are not recorded. Existing packet capture settings apply separately." }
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
        let seconds = (event["at"].as_i64().unwrap_or(0) + duration as i64) / 1000;
        (timestamp(&json!(seconds)), time_of_day(seconds))
    });
    rsx! {
        tr { key: "{id}",
            td { class: "mono", "{text(&event[\"detail\"], \"name\")}" }
            td { class: "mono", "{target}" }
            td { class: "mono", title: "{when(event)}", "{when_time(event)}" }
            td { class: "mono", if let Some((full, time)) = closed { span { title: "{full}", "{time}" } } else { span { class: "faint", "Open" } } }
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
            td { class: "mono", title: "{when(event)}", "{when_time(event)}" }
            td { "{text(event, \"host\")}" }
            td { class: "mono", "{text(&event[\"detail\"], \"qtype\")}" }
            td { class: "mono", "{text(&event[\"detail\"], \"rcode\")}" }
            td { class: "mono", "{answers}" }
            td { Status { value: text(event, "verdict") } }
        }
    }
}

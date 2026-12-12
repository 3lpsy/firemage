use dioxus::prelude::*;
use firemage_webui_provider_api::{text, timestamp};
use serde_json::{Value, json};

pub fn is_websocket(event: &Value) -> bool {
    event["detail"]["protocol"] == "websocket"
}

pub fn state(event: &Value) -> &'static str {
    match event["detail"]["websocket"]["state"].as_str() {
        Some("open") => "Open",
        Some("closed") => "Closed",
        Some("interrupted") => "Interrupted",
        Some("observation_ended") => "Observation ended",
        _ => "",
    }
}

pub fn termination(event: &Value) -> &'static str {
    match event["detail"]["websocket"]["termination"].as_str() {
        Some("peer_eof") => "Peer disconnected",
        Some("io_error") => "Connection error",
        Some("idle_timeout") => "Idle timeout",
        Some("cancelled") => "Connection cancelled",
        Some("process_exit") => "Process interrupted",
        Some("monitoring_disabled") => "Monitoring disabled",
        Some("monitoring_level_changed") => "Monitoring level changed",
        Some("capture_stopped") => "Capture stopped",
        _ => "",
    }
}

pub fn duration(event: &Value) -> String {
    let Some(ms) = event["duration_ms"].as_u64() else {
        return String::new();
    };
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms < 60_000 {
        format!("{:.1} s", ms as f64 / 1000.0)
    } else {
        format!("{}m {}s", ms / 60_000, ms % 60_000 / 1000)
    }
}

pub fn route(event: &Value) -> String {
    let route = &event["detail"]["upstream"];
    if route["mode"] == "direct" {
        "Direct".into()
    } else {
        route["proxy_alias"]
            .as_str()
            .or(route["url"].as_str())
            .unwrap_or("Not recorded")
            .into()
    }
}

pub fn facts(event: &Value) -> Element {
    let session = &event["detail"]["websocket"];
    rsx! {
        dt { "Protocol" } dd { "WebSocket" }
        dt { "Handshake" } dd { "{text(event, \"method\")}" if let Some(status) = event["status"].as_u64() { " · {status}" } }
        dt { "Rule" } dd { "{text(event, \"rule\")}" }
        dt { "Upstream" } dd { class: "mono", "{route(event)}" }
        if session.is_object() {
            dt { "State" } dd { class: if state(event) == "Open" { "net-ws-open" } else { "" }, "{state(event)}" }
            for (key, label) in [("started_at_ms", "Opened"), ("updated_at_ms", "Last update")] {
                if let Some(ms) = session[key].as_i64() {
                    dt { "{label}" } dd { "{timestamp(&json!(ms / 1000))}" }
                }
            }
            dt { "Duration" } dd { "{duration(event)}" }
            if !termination(event).is_empty() {
                dt { if state(event) == "Observation ended" { "Observation" } else { "Termination" } } dd { "{termination(event)}" }
            }
        }
    }
}

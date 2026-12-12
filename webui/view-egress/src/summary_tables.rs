use crate::{
    endpoints::{Endpoints, values},
    model::string,
};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Pager, use_pagination};
use firemage_webui_provider_api::text;
use serde_json::Value;

#[component]
pub(crate) fn Rules(value: Value) -> Element {
    let pagination = use_pagination(String::new());
    let rows = value["http_rules"].as_array();
    if rows.is_none_or(Vec::is_empty) {
        return rsx! { p { class: "small muted", "No matching rules. All HTTP requests are denied." } };
    }
    rsx! {
        div { class: "table-scroll",
            table { class: "compact-table egress-rules-table",
                thead { tr { th { "Action" } th { "Host" } th { "Path" } th { "Methods" } th { "Upstream" } th { "Options" } th { "Policy / rule" } } }
                tbody { for (index, rule) in rows.into_iter().flatten().enumerate().filter(|(index, _)| pagination.range(rows.map_or(0, Vec::len)).contains(index)) {
                    tr {
                        td { if crate::model::is_deny(rule) { "Deny" } else { "Allow" } }
                        td { code { "{crate::model::rule_target(rule)}" } }
                        td { code { r#"{text(rule, "path_prefix")}"# } }
                        td { if string(rule, "methods").is_empty() { "All standard methods" } else { r#"{string(rule, "methods")}"# } }
                        td { if !crate::model::is_deny(rule) { "{effective_route(&value[\"http_routes\"][index])}" } else { span { class: "muted", "None" } } }
                        td {
                            if rule["timeout_secs"].is_number() { div { class: "small", "Timeout {rule[\"timeout_secs\"]} s" } }
                            if rule["websocket"].is_object() { div { class: "small purple", "WebSockets · idle {rule[\"websocket\"][\"idle_timeout_secs\"]} s" } }
                            for (name, source) in rule["headers"].as_object().into_iter().flatten() {
                                div { class: "small purple", if let Some(secret) = source["secret"].as_str() { "{name}: secret {secret}" } else { "{name}: configured literal" } }
                            }
                            if let Some(id) = rule["client_identity"]["identity_id"].as_str() {
                                div { class: "small", Link { to: format!("/credentials/keys/{id}"), "HTTPS client certificate" } }
                            }
                            if let Some(kind) = rule["signing"]["kind"].as_str() {
                                div { class: "small purple", if matches!(kind, "aws_sigv4" | "aws_provider") { "AWS SigV4 signing" } else { "HMAC SHA-256 signing" } }
                            }
                        }
                        td { "{origin(&value[\"http_routes\"][index])}" }
                    }
                } }
            }
            Pager { pagination, total: rows.map_or(0, Vec::len) }
        }
    }
}

#[component]
pub(crate) fn TunnelTable(value: Value) -> Element {
    let pagination = use_pagination(String::new());
    let rows = value["tunnels"].as_array();
    if rows.is_none_or(Vec::is_empty) {
        return rsx! { p { class: "small muted", "No tunnels configured." } };
    }
    rsx! {
        div { class: "table-scroll",
            table { class: "compact-table egress-tunnels-table",
                thead { tr { th { "Name" } th { "Guest endpoint" } th { "Destination" } th { "Upstream" } th { "Status" } th { "Policy / rule" } } }
                tbody { for tunnel in pagination.slice(rows.map_or(&[][..], Vec::as_slice)) {
                    tr {
                        td { r#"{text(tunnel, "name")}"# }
                        td { Endpoints { values: values(tunnel, "endpoints", "endpoint") } }
                        td { code { "{crate::model::destination_label(tunnel)}" } }
                        td { if crate::model::is_unix(tunnel) { "Host Unix socket" } else { "{effective_route(&tunnel[\"upstream\"])}" } }
                        td { if crate::model::is_unix(tunnel) { "{crate::unix_grants::status_label(&tunnel[\"socket_status\"])}" } else if value["active"].as_bool().unwrap_or(false) { "Active" } else { "Configured" } }
                        td { "{origin(&tunnel[\"upstream\"])}" }
                    }
                } }
            }
            Pager { pagination, total: rows.map_or(0, Vec::len) }
        }
    }
}

pub(crate) fn effective_route(route: &Value) -> String {
    match route["mode"].as_str() {
        Some("direct") => "Direct".into(),
        Some("proxy") => route["proxy_alias"]
            .as_str()
            .or(route["url"].as_str())
            .unwrap_or("Upstream proxy")
            .into(),
        _ => "Unavailable".into(),
    }
}

pub(crate) fn origin(route: &Value) -> String {
    let source = &route["origin"];
    if let Some(id) = source["policy"]["id"].as_str() {
        format!(
            "{} r{} / rule {}",
            id,
            source["policy"]["revision"],
            source["index"].as_u64().unwrap_or(0) + 1
        )
    } else {
        "Inline policy".into()
    }
}

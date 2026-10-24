use crate::proxy_details::ProxyDetails;
use dioxus::prelude::*;
use firemage_webui_component_controls::{Pager, use_pagination};
use firemage_webui_provider_api::text;
use serde_json::Value;

#[component]
pub fn SocksSummary(value: Value) -> Element {
    let status = &value["socks"];
    let endpoints = crate::endpoints::values(status, "endpoints", "endpoint");
    let endpoint = endpoints.first().cloned().unwrap_or_default();
    let pagination = use_pagination(String::new());
    let rows = status["rules"].as_array().cloned().unwrap_or_default();
    rsx! {
        if status.is_null() { p { class: "small muted", "No SOCKS destinations are allowed by the attached policies." } }
        else {
            ProxyDetails {
                endpoints,
                help_title: "Set up the SOCKS5 proxy",
                help: rsx! {
                    p { "SOCKS allow rules in the attached policies enable the TCP or UDP listener. Edit those policies to change permitted destinations and transports." }
                    p { "OCI guests load /firemage/input/firemage/environment.sh automatically. For custom images, source this script. Configure applications to use FIREMAGE_SOCKS5_PROXY; Firemage does not set ALL_PROXY." }
                    p { "Policy and listener changes apply immediately. Guest environment variables update on the next boot." }
                },
                facts: rsx! {
                    dt { "TCP" } dd { if status["tcp_enabled"] == true { "Enabled" } else { "Disabled" } }
                    dt { "UDP" } dd { if status["udp_enabled"] == true { "Enabled" } else { "Disabled" } }
                    dt { "Connections" } dd { "{status[\"active_connections\"]}" }
                    dt { "UDP associations" } dd { "{status[\"active_associations\"]}" }
                },
                environment_id: "vm-socks-environment",
                environment: format!("export FIREMAGE_SOCKS5_PROXY={endpoint}"),
            }
            if status["udp_startup_hold_secs"].as_u64().unwrap_or(0) > 0 { p { role: "status", "UDP startup hold: {status[\"udp_startup_hold_secs\"]} seconds remaining." } }
            h4 { "Rules" }
            div { class: "table-scroll", table { class: "compact-table",
                thead { tr { th { "Action" } th { "Protocol" } th { "Destination" } th { "Ports" } th { "Connection" } th { "Policy / rule" } } }
                tbody { for (index,rule) in rows.iter().enumerate().filter(|(index,_)| pagination.range(rows.len()).contains(index)) {
                    tr {
                        td { if rule["action"] == "deny" { "Deny" } else { "Allow" } }
                        td { "{text(rule,\"transport\").to_ascii_uppercase()}" }
                        td { {destination(rule)} }
                        td { "{rule[\"ports\"][\"first\"]} to {rule[\"ports\"][\"last\"]}" }
                        td { "{crate::summary_tables::effective_route(&status[\"routes\"][index])}" }
                        td { "{crate::summary_tables::origin(&status[\"routes\"][index])}" }
                    }
                } }
            } }
            Pager { pagination, total: rows.len() }
        }
    }
}

pub(crate) fn destination(rule: &Value) -> String {
    text(
        &rule["destination"],
        if rule["destination"]["kind"] == "network" {
            "cidr"
        } else {
            "host"
        },
    )
}

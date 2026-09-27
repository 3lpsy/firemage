use dioxus::prelude::*;
use firemage_webui_component_controls::size;
use firemage_webui_routes::NetworkTab;
use serde_json::Value;

/// One-line totals above the table; the capture dot shows while the session is live.
#[component]
pub fn Strip(summary: Value) -> Element {
    let n = |key: &str| summary[key].as_u64().unwrap_or(0);
    let pcap = summary["level"] == "pcap";
    rsx! {
        div { class: "net-strip",
            span { b { "{size(n(\"allowed_bytes\"))}" } "allowed" }
            span { b { "{n(\"denied_packets\")}" } "denied packets" }
            span { b { "{n(\"rows\")}" } span { class: "cap", " / {n(\"row_cap\")} rows" } }
            if pcap {
                span { b { "{size(n(\"pcap_bytes\"))}" } span { class: "cap", " / {size(n(\"pcap_cap\"))} pcap" } }
            }
            if summary["active"] == true { span { class: "capturing", "Capturing" } }
            else if summary["enabled"] == false { span { class: "cap", "Monitoring off" } }
        }
    }
}

/// Empty-state title per sub tab.
pub fn empty_title(tab: NetworkTab) -> &'static str {
    match tab {
        NetworkTab::Flows => "No flows recorded",
        NetworkTab::Proxy => "No proxy requests recorded",
        NetworkTab::Tunnels => "No tunnel sessions recorded",
        NetworkTab::Dns => "No DNS queries recorded",
    }
}

/// Why the table is empty: monitoring off, or what the network policy lets through.
pub fn empty_copy(policy: &str, enabled: bool) -> &'static str {
    if !enabled {
        return "Monitoring is off for this VM. Enable it in the VM form's Network section.";
    }
    match policy {
        "isolated" => {
            "This network is isolated: nothing passes the host, only dropped packet counts are recorded."
        }
        "host-only" => {
            "Only flows to the configured host address pass; everything else is dropped."
        }
        "firemage-only" => {
            "Proxy requests and tunnel sessions are recorded; every other destination, including DNS, is dropped."
        }
        "unrestricted" => {
            "Flows with SNI, DNS names and HTTP hosts are recorded; only spoofed frames are dropped."
        }
        _ => "Nothing has been recorded yet.",
    }
}

/// Empty state plus the rule counters, which still count dropped packets on an isolated network.
#[component]
pub fn EmptyState(tab: NetworkTab, summary: Value) -> Element {
    let enabled = summary["enabled"].as_bool().unwrap_or(false);
    let policy = summary["policy"].as_str().unwrap_or_default().to_owned();
    let counters: Vec<Value> = summary["rule_counters"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    rsx! {
        div { class: "empty",
            h3 { "{empty_title(tab)}" }
            p { "{empty_copy(&policy, enabled)}" }
        }
        if !counters.is_empty() {
            h3 { class: "net-counters-title", "Rule counters" }
            table { class: "net-counters",
                thead { tr { th { "LABEL" } th { class: "num", "PACKETS" } th { class: "num", "BYTES" } } }
                tbody {
                    for counter in counters {
                        tr { key: "{counter[\"label\"]}",
                            td { class: "mono", "{counter[\"label\"].as_str().unwrap_or_default()}" }
                            td { class: "num", "{counter[\"packets\"].as_u64().unwrap_or(0)}" }
                            td { class: "num", "{size(counter[\"bytes\"].as_u64().unwrap_or(0))}" }
                        }
                    }
                }
            }
        }
    }
}

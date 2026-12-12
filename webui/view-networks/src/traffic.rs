use dioxus::prelude::*;
use firemage_webui_component_controls::{Notice, Pager, size, use_pagination};
use firemage_webui_provider_api::{encode, get};
use serde_json::Value;

/// Selectable window ending now: label, select value and length in milliseconds.
const WINDOWS: [(&str, &str, i64); 3] = [
    ("Last hour", "1h", 60 * 60 * 1000),
    ("Last 24 hours", "24h", 24 * 60 * 60 * 1000),
    ("Last 7 days", "7d", 7 * 24 * 60 * 60 * 1000),
];

/// Expanded network row: monitored traffic per VM plus top destinations for one window.
#[component]
pub fn Traffic(id: String, name: String) -> Element {
    let mut window = use_signal(|| "24h".to_owned());
    let network = id.clone();
    let traffic = use_resource(move || {
        let id = network.clone();
        let length = WINDOWS
            .iter()
            .find(|(_, value, _)| *value == window())
            .map_or(WINDOWS[1].2, |(_, _, length)| *length);
        async move {
            let until = js_sys::Date::now() as i64;
            get(&format!(
                "/v1/networks/{}/traffic?since={}&until={until}",
                encode(&id),
                until - length
            ))
            .await
        }
    });
    rsx! {
        style { {include_str!("traffic.css")} }
        div { class: "network-traffic",
            div { class: "heading compact",
                h3 { "Traffic on {name}" }
                select { id: "network-window-{id}", "aria-label": "Traffic window", value: "{window}",
                    onchange: move |event| window.set(event.value()),
                    for (label, value, _) in WINDOWS { option { key: "{value}", value: "{value}", selected: window() == value, "{label}" } }
                }
            }
            match traffic.read().as_ref() {
                Some(Ok(value)) => rsx! { Report { value: value.clone() } },
                Some(Err(message)) => rsx! { Notice { message: message.clone() } },
                None => rsx! { p { role: "status", class: "muted", "Loading traffic…" } },
            }
        }
    }
}

#[component]
fn Report(value: Value) -> Element {
    let pagination = use_pagination(String::new());
    let vms: Vec<Value> = value["vms"].as_array().cloned().unwrap_or_default();
    let destinations: Vec<(String, u64)> = value["top_destinations"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| Some((row[0].as_str()?.to_owned(), row[1].as_u64()?)))
                .collect()
        })
        .unwrap_or_default();
    let bytes = |vm: &Value, key: &str| size(vm[key].as_u64().unwrap_or(0));
    if vms.is_empty() && destinations.is_empty() {
        return rsx! { p { class: "muted small", "No monitored traffic in this window." } };
    }
    rsx! {
        div { class: "network-traffic-grid",
            div {
            table { class: "network-traffic-vms",
                thead { tr { th { "VM" } th { class: "num", "BYTES IN" } th { class: "num", "BYTES OUT" } th { class: "num", "DENIED" } th { class: "num", "ROWS" } } }
                tbody {
                    for vm in pagination.slice(&vms).iter().cloned() {
                        tr { key: "{vm[\"id\"]}",
                            td {
                                Link { class: "table-link", to: format!("/vms/{}/network", vm["id"].as_str().unwrap_or_default()), "{vm[\"name\"].as_str().unwrap_or_default()}" }
                                if let Some(detail) = crate::model::traffic_detail(&vm) { small { "{detail}" } }
                            }
                            td { class: "num mono", "{bytes(&vm, \"bytes_in\")}" }
                            td { class: "num mono", "{bytes(&vm, \"bytes_out\")}" }
                            td { class: "num mono", "{vm[\"denied\"].as_u64().unwrap_or(0)}" }
                            td { class: "num mono", "{vm[\"rows\"].as_u64().unwrap_or(0)}" }
                        }
                    }
                }
            }
            Pager { pagination, total: vms.len(), label: "Network VM pages" }
            }
            div {
                h4 { "Top destinations" }
                if destinations.is_empty() { p { class: "muted small", "No destinations recorded." } }
                ul { class: "network-destinations",
                    for (host, total) in destinations {
                        li { key: "{host}", span { class: "mono", "{host}" } span { class: "mono num", "{size(total)}" } }
                    }
                }
                p { class: "small muted", "{value[\"denied\"].as_u64().unwrap_or(0)} denied packets in this window." }
            }
        }
    }
}

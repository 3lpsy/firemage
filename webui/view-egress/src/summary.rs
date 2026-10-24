use dioxus::prelude::*;
use firemage_webui_component_controls::Status;
use firemage_webui_routes::EgressTab;
use serde_json::Value;

#[component]
pub fn Summary(value: Value, tab: EgressTab) -> Element {
    match tab {
        EgressTab::Policy => {
            let enabled = value["enabled"].as_bool().unwrap_or(false);
            let active = value["active"].as_bool().unwrap_or(false);
            rsx! {
                div { class: "egress-state",
                    Status { value: if active { "running" } else if enabled { "configured" } else { "disabled" } }
                    span { class: "small muted",
                        if active { "Listeners active" } else if enabled { "Configured. Listeners start with the VM." } else { "No egress configured" }
                    }
                }
            }
        }
        EgressTab::Proxy => rsx! { crate::summary_proxy::Proxy { value } },
        EgressTab::Rules => rsx! { crate::summary_tables::Rules { value } },
        EgressTab::Socks => rsx! { crate::socks_summary::SocksSummary { value } },
        EgressTab::Tunnels => rsx! { crate::summary_tables::TunnelTable { value } },
    }
}

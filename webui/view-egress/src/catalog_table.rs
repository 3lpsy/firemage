use crate::catalog_model;
use dioxus::prelude::*;
use firemage_webui_component_layout::{CatalogRow, CatalogTable};
use firemage_webui_provider_api::text;
use serde_json::Value;

/// Policy rows summarize their distinct routes; proxy rows show endpoint and usage.
#[component]
pub fn EgressRows(
    proxies: bool,
    rows: Vec<Value>,
    selected: String,
    upstreams: Vec<Value>,
) -> Element {
    let kind = if proxies { "proxies" } else { "policies" };
    let headers: &'static [&'static str] = if proxies {
        &["Alias", "Endpoint", "Policies", "VMs"]
    } else {
        &["Alias", "Routes", "VMs"]
    };
    rsx! {
        CatalogTable { headers,
            for row in rows {
                {
                    let id = text(&row, "id");
                    let open = id == selected;
                    let target = if open { kind.to_owned() } else { format!("{kind}/{id}") };
                    rsx! {
                        CatalogRow { key: "{id}", label: text(&row, "alias"), href: "#egress/{kind}/{id}", open,
                            toggle_title: "Toggle egress details",
                            detail: if proxies { String::new() } else { catalog_model::policy_summary(&row) },
                            ontoggle: move |_| crate::catalog::navigate(&target),
                            td { if proxies { "{text(&row[\"proxy\"], \"url\")}" } else { "{catalog_model::upstream_label(&row, &upstreams)}" } }
                            if proxies { td { "{catalog_model::usage(&row, \"policy\")}" } }
                            td { "{catalog_model::usage(&row, \"vm\")}" }
                        }
                    }
                }
            }
        }
    }
}

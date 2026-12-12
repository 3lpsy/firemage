use dioxus::prelude::*;
use firemage_webui_component_controls::{Pager, size, use_pagination};
use firemage_webui_component_layout::{CatalogRow, CatalogTable};
use firemage_webui_provider_api::{text, timestamp};
use serde_json::Value;

pub fn navigate(id: &str) {
    let path = if id.is_empty() {
        "/snapshots".into()
    } else {
        format!("/snapshots/{id}")
    };
    firemage_webui_routes::navigate_path(&path);
}

#[component]
pub fn Inventory(
    snapshots: Vec<Value>,
    #[props(default)] selected: String,
    #[props(default)] vm_scope: bool,
    #[props(default)] resource_total: Option<usize>,
    #[props(default)] filter_key: String,
) -> Element {
    let pagination = use_pagination(filter_key);
    let count = snapshots.len();
    let headers: &'static [&'static str] = if vm_scope {
        &["Alias", "Saved", "Size"]
    } else {
        &["Alias", "Source VM", "Saved", "Size"]
    };
    rsx! {
        CatalogTable { headers,
            for snapshot in pagination.slice(&snapshots).iter().cloned() {
                {
                    let id = text(&snapshot, "id");
                    let open = id == selected;
                    let target = if open { String::new() } else { id.clone() };
                    rsx! {
                        CatalogRow { key: "{id}", label: text(&snapshot, "alias"), href: "/snapshots/{id}", open,
                            toggle_title: "Toggle snapshot details", ontoggle: move |_| navigate(&target),
                            if !vm_scope { td { "{text(&snapshot, \"source_vm_name\")}" } }
                            td { "{timestamp(&snapshot[\"created_at\"])}" }
                            td { "{size(snapshot[\"size_bytes\"].as_u64().unwrap_or(0))}" }
                        }
                    }
                }
            }
        }
        Pager { pagination, total: count, resource_total, label: "Snapshot pages" }
    }
}

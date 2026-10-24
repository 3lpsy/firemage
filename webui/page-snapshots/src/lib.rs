mod controls;
mod drawer;
mod inventory;
mod model;
mod requirements;
mod restore;
mod save;
mod upload;
mod vm_picker;
pub use controls::VmSnapshots;
use dioxus::prelude::*;
use firemage_webui_component_controls::{Empty, Icon, Notice};
use firemage_webui_provider_api::text;
use firemage_webui_provider_auth::use_auth;
use serde_json::Value;

#[component]
pub fn Snapshots() -> Element {
    let auth = use_auth();
    let mut rows = use_resource(model::snapshots);
    let selected = firemage_webui_routes::use_snapshot_id();
    let mut search = use_signal(String::new);
    let mut filter = use_signal(String::new);
    let mut uploading = use_signal(|| false);
    let mut saving = use_signal(|| false);
    rsx! {
        style { {include_str!("style.css")} }
        div { class: "snapshot-page",
            div { class: "heading",
                div {
                    div { class: "eyebrow", "COMPUTE" }
                    h1 { "Snapshots" }
                }
                div { class: "actions",
                    button { class: "icon-button", title: "Refresh snapshots", "aria-label": "Refresh snapshots", onclick: move |_| rows.restart(), Icon { name: "refresh", size: 16 } }
                    if auth.is_admin() {
                        button { title: "Upload snapshot", "aria-label": "Upload snapshot", onclick: move |_| uploading.set(true), Icon { name: "upload", size: 16 } "Upload" }
                        button { class: "primary", onclick: move |_| saving.set(true), "Save VM snapshot" }
                    }
                }
            }
            {
                let loaded = rows.read().as_ref().and_then(|result| result.as_ref().ok()).cloned().unwrap_or_default();
                let filtered: Vec<Value> = loaded.iter().filter(|snapshot| model::is_shown(snapshot, &search(), &filter())).cloned().collect();
                rsx! {
                    // The filter keys on trust or source VM; the totals count the listed rows.
                    div { class: "toolbar snapshot-toolbar",
                        input { id: "snapshot-search", r#type: "search", placeholder: "Search snapshots or source VM", "aria-label": "Search snapshots", value: r#"{search}"#, oninput: move |event| search.set(event.value()) }
                        firemage_webui_component_controls::ResourceSelect { id: "snapshot-filter", aria_label: "Filter snapshots", value: filter(), placeholder: "All snapshots",
                            options: [("trusted".to_owned(), "Trusted".to_owned()), ("untrusted".to_owned(), "Untrusted".to_owned())].into_iter()
                                .chain(model::source_names(&loaded).into_iter().map(|name| (format!("vm:{name}"), format!("Source VM: {name}")))).collect(),
                            onchange: move |value| filter.set(value),
                        }
                        if !loaded.is_empty() { span { class: "count", "{model::totals(&filtered)}" } }
                    }
                }
            }
            match rows.read().as_ref() {
                Some(Ok(snapshots)) => {
                    let filtered: Vec<Value> = snapshots.iter().filter(|snapshot| model::is_shown(snapshot, &search(), &filter())).cloned().collect();
                    let detail = snapshots.iter().find(|snapshot| text(snapshot, "id") == selected()).cloned();
                    rsx! {
                        div { class: if detail.is_some() { "snapshot-catalog with-drawer" } else { "snapshot-catalog" },
                            div {
                                if snapshots.is_empty() { Empty { title: "No snapshots yet", description: "Save a paused VM or upload a snapshot bundle." } }
                                else {
                                    inventory::Inventory { snapshots: filtered, selected: selected(), resource_total: snapshots.len(), filter_key: format!("{}|{}", search(), filter()) }
                                }
                            }
                            for snapshot in detail.clone() {
                                drawer::Drawer { key: r#"{text(&snapshot, "id")}"#, snapshot, onclose: move |_| inventory::navigate(""), onchanged: move |_| rows.restart() }
                            }
                        }
                    }
                },
                Some(Err(error)) => rsx! { Notice { message: error.clone() } },
                None => rsx! { p { role: "status", "Loading snapshots…" } },
            }
            if uploading() { upload::Upload { onclose: move |_| uploading.set(false), onsaved: move |id: String| { uploading.set(false); inventory::navigate(&id); rows.restart(); } } }
            if saving() { save::Save { onclose: move |_| saving.set(false), onsaved: move |id: String| { saving.set(false); inventory::navigate(&id); rows.restart(); } } }
        }
    }
}

#[cfg(test)]
mod tests;

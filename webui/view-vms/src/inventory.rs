use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, RowDisclosure, Status};
use firemage_webui_provider_api::text;
use serde_json::Value;

pub fn kind_label(vm: &Value) -> &'static str {
    if vm["spec"]["kind"] == "job" {
        "Job"
    } else {
        "Persistent"
    }
}

/// Inventory rows: name and source, description, type badge, state, capacity and detail toggles.
#[component]
pub fn VmTable(rows: Vec<Value>, selected: Signal<String>, has_detail: bool) -> Element {
    rsx! {
        table {
            thead {
                tr {
                    th { "NAME / SOURCE" }
                    th { "DESCRIPTION" }
                    th { "TYPE" }
                    th { "STATE" }
                    th { "CPU / MEMORY" }
                    th { "aria-label": "Details" }
                }
            }
            tbody {
                for vm in rows.iter() {
                    tr {
                        key: r#"{vm["id"].as_str().unwrap_or_default()}"#,
                        class: if vm["id"] == selected() { "vm-row selected" } else { "vm-row" },
                        onclick: {
                            let id = text(vm, "id");
                            move |_| selected.set(if selected() == id { String::new() } else { id.clone() })
                        },
                        td {
                            Link {
                                class: "table-link",
                                to: format!("/vms/{}/overview", text(vm, "id")),
                                onclick: move |event: MouseEvent| event.stop_propagation(),
                                r#"{vm["spec"]["name"].as_str().unwrap_or_default()}"#
                            }
                            small {
                                r#"{vm["spec"]["rootfs"]["kind"].as_str().unwrap_or("External socket")}"#
                            }
                        }
                        td { class: "vm-description", title: text(&vm["spec"], "description"),
                            {text(&vm["spec"], "description")}
                        }
                        td {
                            span { class: "status status-{vm[\"spec\"][\"kind\"].as_str().unwrap_or(\"persistent\")}",
                                span { class: "status-dot" }
                                "{kind_label(vm)}"
                            }
                        }
                        td {
                            Status { value: firemage_webui_component_controls::vm_status(vm) }
                        }
                        td { class: "mono",
                            r#"{vm["spec"]["vcpus"]} / {vm["spec"]["memory_mib"]} MiB"#
                        }
                        td { class: "vm-row-chevron",
                            Link { class: "icon-button vm-open-page", to: format!("/vms/{}/overview", text(vm, "id")), title: "Open full page", "aria-label": format!("Open {} full page", text(&vm["spec"], "name")), onclick: move |event: MouseEvent| event.stop_propagation(),
                                Icon { name: "external", size: 16 }
                            }
                            RowDisclosure { open: vm["id"] == selected(),
                                label: format!("Toggle {} details", text(&vm["spec"], "name")),
                                controls: if has_detail { "vm-detail" } else { "" },
                                onclick: { let id = text(vm, "id"); move |_| {
                                    selected.set(if selected() == id { String::new() } else { id.clone() });
                                } },
                            }
                        }
                    }
                }
            }
        }
    }
}

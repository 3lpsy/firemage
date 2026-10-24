//! Live host capacity and runtime prerequisites.
mod updater;
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_api::get;
#[component]
pub fn Host() -> Element {
    let mut refresh = use_signal(|| 0);
    let host = use_resource(move || {
        let _ = refresh();
        async { get("/v1/host").await }
    });
    rsx! {
        div { class: "heading",
            div {
                div { class: "eyebrow", "OBSERVABILITY" }
                h1 { "Host" }
            }
            div { class: "actions",
                if firemage_webui_provider_auth::use_auth().is_admin() { updater::Updater {} }
                button { class: "icon-button", title: "Refresh host", "aria-label": "Refresh host", onclick: move |_| refresh += 1, Icon { name: "refresh", size: 16 } }
            }
        }
        match host.read().as_ref() {
            Some(Ok(v)) => rsx! {
                div { class: "metrics",
                    Metric { label: "Host CPUs", value: v["cpus"].to_string() }
                    Metric {
                        label: "Total memory",
                        value: format!("{:.1}", v["memory_total_bytes"].as_u64().unwrap_or(0) as f64 / 1073741824.),
                        unit: "GiB",
                    }
                    Metric {
                        label: "Available memory",
                        value: format!(
                            "{:.1}",
                            v["memory_available_bytes"].as_u64().unwrap_or(0) as f64 / 1073741824.,
                        ),
                        unit: "GiB",
                    }
                    Metric { label: "Running VMs", value: v["vms"]["running"].to_string() }
                }
                if let Some(storage) = v.get("storage").filter(|storage| storage.is_object()) {
                    section { class: "host-panel host-storage", h2 { "Storage" }
                        div { class: "table-scroll", table { class: "compact-table", thead { tr { th { "Directory" } th { "Path" } th { "Disk used" } } }
                            tbody { for row in storage["directories"].as_array().into_iter().flatten() { tr {
                                td { {row["name"].as_str().unwrap_or_default()} }
                                td { class: "mono small", {row["path"].as_str().unwrap_or_default()} }
                                td { {size(row["allocated_bytes"].as_u64().unwrap_or_default())} if row["complete"] != true { " or more (partial)" } }
                            } } }
                        }
                        }
                        p { class: "small muted", "Allocated disk space, excluding separately listed folders. Hard links count once; filesystem-shared extents may count more than once. Updated at most once per minute." }
                        p { class: "small muted", "Measured " {firemage_webui_provider_api::timestamp(&storage["measured_at"])} }
                    }
                }
                section { class: "host-panel",
                    h2 { "Runtime" }
                    dl { class: "key-values",
                        dt { "Firemage" }
                        dd { r#"{v["version"].as_str().unwrap_or_default()}"# }
                        dt { "KVM" }
                        dd {
                            Status { value: (if v["kvm_available"] == true { "available" } else { "unavailable" }).to_owned() }
                        }
                        dt { "Uptime" }
                        dd { r#"{v["uptime_seconds"].as_u64().unwrap_or(0)/60} minutes"# }
                        dt { "Virtual machines" }
                        dd { r#"{v["vms"]["total"]}"# }
                        dt { "Networks" }
                        dd { r#"{v["networks"]}"# }
                        dt { "Users" }
                        dd { r#"{v["users"]}"# }
                    }
                    p { class: "muted small",
                        "Host availability does not guarantee that every guest image can boot. Inspect VM logs for guest-specific failures."
                    }
                }
            },
            Some(Err(e)) => rsx! {
                Notice { message: e.clone() }
            },
            None => rsx! {
                p { class: "muted", "Loading host…" }
            },
        }
    }
}

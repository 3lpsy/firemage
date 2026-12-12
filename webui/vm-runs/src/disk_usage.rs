use dioxus::prelude::*;
use firemage_webui_component_controls::{Info, size};
use serde_json::Value;

#[component]
pub(crate) fn DiskUsage(run: Value) -> Element {
    let usage = &run["disk_usage"];
    let used = usage["used_bytes"].as_u64();
    let shared = usage["shared_bytes"].as_u64();
    let allocated = usage["allocated_bytes"].as_u64();
    let capacity = usage["capacity_bytes"]
        .as_u64()
        .or_else(|| run["disk_bytes"].as_u64());
    let headline = used.map(size).unwrap_or_else(|| {
        allocated
            .map(|v| format!("{} allocated", size(v)))
            .unwrap_or_else(|| "Unknown".into())
    });
    rsx! {
        span { class: "disk-usage",
            span { class: "mono", "{headline}" }
            Info { title: format!("Disk usage for run #{}", run["number"]),
                dl { class: "key-values",
                    dt { "Used" } dd { "{amount(used)}" }
                    dt { "Shared" } dd { "{amount(shared)}" }
                    if used.is_none() { dt { "Allocated" } dd { "{amount(allocated)}" } }
                    dt { "Capacity" } dd { "{amount(capacity)}" }
                }
                if used.is_some() {
                    p { "Used belongs only to this run. Shared blocks also belong to other disks. Estimates exclude logs and network captures." }
                } else if allocated.is_some() {
                    p { "Allocated includes any shared blocks. This filesystem cannot report the sharing breakdown reliably." }
                } else {
                    p { "Disk allocation is unavailable. Capacity is not space consumed." }
                }
            }
        }
    }
}

fn amount(bytes: Option<u64>) -> String {
    bytes.map(size).unwrap_or_else(|| "Unknown".into())
}

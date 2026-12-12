use dioxus::prelude::*;
use serde_json::Value;

#[component]
pub(super) fn MaintenanceProgress(operation: Value) -> Element {
    let kind = operation["kind"].as_str().unwrap_or("rebuild");
    let phase = operation["phase"].as_str().unwrap_or("preparing");
    let label = match phase {
        "preparing" => "Pulling image and preparing replacement disk…",
        "replacing" => "Replacing prepared disk…",
        "shutting-down" => "Waiting for the guest to shut down…",
        "starting" => "Starting VM…",
        "complete" if kind == "refresh-base" => {
            "Base image refreshed. The Job is ready for its next run."
        }
        "complete" if kind == "restart" => "VM restarted.",
        "complete" => "Root disk rebuilt.",
        "failed" => "VM maintenance failed.",
        "interrupted" => "VM maintenance was interrupted.",
        _ => "Waiting for server status…",
    };
    rsx! {
        div { class: "root-maintenance-status", role: "status",
            p { "{label}" }
            if let Some(error) = operation["error"].as_str() {
                p { class: "error small", "{error}" }
            }
        }
    }
}

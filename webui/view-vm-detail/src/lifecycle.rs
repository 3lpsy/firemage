use crate::actions_help::ActionsHelp;
use dioxus::prelude::*;
use serde_json::Value;

/// Lifecycle row: state-driven actions, Start with overrides for Jobs, Duplicate, Configure,
/// Delete VM and the actions help. `onaction` runs a VM action; `confirm` names one to confirm.
#[component]
pub fn LifecycleBar(
    vm: Value,
    networks: Value,
    busy: Signal<bool>,
    interruptible: bool,
    confirm: Signal<String>,
    delete_snapshots: Signal<bool>,
    duplicating: Signal<bool>,
    overriding: Signal<bool>,
    onaction: EventHandler<String>,
    onedit: EventHandler<()>,
) -> Element {
    let (mut confirm, mut delete_snapshots, mut duplicating, mut overriding) =
        (confirm, delete_snapshots, duplicating, overriding);
    let editable = firemage_webui_component_controls::is_vm_stable(&vm);
    let deletable = firemage_webui_component_controls::is_vm_stopped(&vm);
    let is_job = vm["spec"]["kind"] == "job";
    let shutting_down = firemage_webui_component_controls::is_vm_shutting_down(&vm);
    let maintenance = crate::root_disk::is_maintenance_active(&vm);
    rsx! {
        if vm["state"] == "stopping" {
            p { role: "status", class: "vm-stop-progress", "Stopping · {stop_phase(&vm)}" }
        } else if shutting_down {
            p { role: "status", class: "vm-shutdown-progress",
                if vm["shutdown_operation"]["phase"] == "unconfirmed" {
                    "Shutdown delivery is unconfirmed. Waiting for the guest to exit."
                } else {
                    "Shutting down · Waiting for the guest to exit"
                }
            }
        }
        div { class: "actions wrap",
            for (label, command, enabled) in controls(&vm, &networks) {
                if enabled {
                    button { disabled: busy() && !(command == "stop" && interruptible), class: if command == "start" { "primary" } else if command == "stop" { "danger subtle" } else { "" },
                        onclick: move |_| if command == "stop" { confirm.set("stop".into()) } else { onaction.call(command.into()) },
                        "{label}"
                    }
                }
                if command == "start" && enabled && is_job {
                    button { disabled: busy(), onclick: move |_| overriding.set(true), "Start with overrides" }
                }
            }
            button { disabled: busy() || maintenance || shutting_down || vm["spec"]["socket"].is_string(), onclick: move |_| duplicating.set(true), "Duplicate VM" }
            div { class: "actions",
                button { disabled: busy() || maintenance || !editable, onclick: move |_| onedit.call(()), "Configure" }
                button { class: "danger subtle", disabled: busy() || maintenance || !deletable,
                    title: "Stop the VM before deleting its managed disks and files",
                    onclick: move |_| { delete_snapshots.set(false); confirm.set("delete".into()); },
                    "Delete VM"
                }
                ActionsHelp {}
            }
        }
    }
}

/// Lifecycle actions as (label, command, enabled) for the VM's state, type and network policy.
pub fn controls(vm: &Value, networks: &Value) -> Vec<(&'static str, &'static str, bool)> {
    let state = vm["state"].as_str().unwrap_or_default();
    let shutting_down = firemage_webui_component_controls::is_vm_shutting_down(vm);
    let maintenance = crate::root_disk::is_maintenance_active(vm);
    let spec = &vm["spec"];
    let editable = matches!(state, "defined" | "stopped" | "failed");
    // Jobs run only through Start: no prepared (ready) state and no manual launch.
    let is_job = spec["kind"] == "job";
    let unrestricted_network = spec["network"].is_null()
        || networks
            .as_array()
            .and_then(|rows| {
                rows.iter()
                    .find(|net| net["id"] == spec["network"]["network"])
                    .or_else(|| {
                        rows.iter()
                            .find(|net| net["name"] == spec["network"]["network"])
                    })
            })
            .is_some_and(|net| net["policy"]["mode"] != "firemage-only");
    let manual = matches!(
        spec["security"]["mode"].as_str(),
        Some("trusted" | "external")
    ) && unrestricted_network;
    vec![
        (
            "Start",
            "start",
            !maintenance && (editable || state == "ready"),
        ),
        ("Prepare", "prepare", !maintenance && editable && !is_job),
        (
            "Launch",
            "launch",
            !maintenance && editable && manual && !is_job,
        ),
        (
            "Pause",
            "pause",
            !maintenance && state == "running" && !shutting_down,
        ),
        (
            "Resume",
            "resume",
            !maintenance && state == "paused" && !shutting_down,
        ),
        (
            "Shut down",
            "shutdown",
            !maintenance && state == "running" && !shutting_down,
        ),
        (
            "Force Stop",
            "stop",
            !spec["socket"].is_string()
                && matches!(
                    state,
                    "ready" | "running" | "paused" | "starting" | "unknown" | "failed"
                ),
        ),
        ("Refresh", "refresh", true),
    ]
}

fn stop_phase(vm: &Value) -> &'static str {
    match vm["stop_operation"]["phase"].as_str() {
        Some("syncing-mounts") => "Finishing mount synchronization",
        Some("stopping-process") => "Waiting for the VM process to exit",
        Some("cleaning-up") => "Releasing VM resources",
        _ => "Waiting for the current operation",
    }
}

#[cfg(test)]
mod tests;

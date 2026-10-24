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
            button { disabled: busy() || shutting_down || vm["spec"]["socket"].is_string(), onclick: move |_| duplicating.set(true), "Duplicate VM" }
            div { class: "actions",
                button { disabled: busy() || !editable, onclick: move |_| onedit.call(()), "Configure" }
                button { class: "danger subtle", disabled: busy() || !deletable,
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
        ("Start", "start", editable || state == "ready"),
        ("Prepare", "prepare", editable && !is_job),
        ("Launch", "launch", editable && manual && !is_job),
        ("Pause", "pause", state == "running" && !shutting_down),
        ("Resume", "resume", state == "paused" && !shutting_down),
        (
            "Shut down",
            "shutdown",
            state == "running" && !shutting_down,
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
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn graceful_shutdown_retains_only_refresh_and_owned_force_stop() {
        for phase in ["accepted", "unconfirmed"] {
            let vm = json!({"state":"running", "shutdown_operation":{"phase":phase}, "spec":{}});
            let available: Vec<_> = controls(&vm, &Value::Null)
                .into_iter()
                .filter(|(_, _, enabled)| *enabled)
                .map(|(_, action, _)| action)
                .collect();
            assert_eq!(available, ["stop", "refresh"]);
            let mut external = vm;
            external["spec"]["socket"] = json!("/run/external.sock");
            let available: Vec<_> = controls(&external, &Value::Null)
                .into_iter()
                .filter(|(_, _, enabled)| *enabled)
                .map(|(_, action, _)| action)
                .collect();
            assert_eq!(available, ["refresh"]);
        }
    }
    #[test]
    fn start_prepares_while_manual_launch_requires_an_unprepared_unrestricted_vm() {
        let enabled = |state, mode, network, action| {
            controls(
                &json!({"state":state,"spec":{"security":{"mode":mode},"network":network}}),
                &json!([{"name":"review","policy":{"mode":"firemage-only"}}]),
            )
            .into_iter()
            .find(|(_, cmd, _)| *cmd == action)
            .unwrap()
            .2
        };
        for state in ["defined", "stopped", "failed", "ready"] {
            assert!(enabled(state, "jailed", Value::Null, "start"));
            assert!(!enabled(state, "jailed", Value::Null, "launch"));
        }
        assert!(enabled("ready", "jailed", Value::Null, "stop"));
        assert!(enabled("defined", "trusted", Value::Null, "launch"));
        assert!(!enabled("ready", "trusted", Value::Null, "launch"));
        assert!(!enabled(
            "defined",
            "trusted",
            json!({"network":"review"}),
            "launch"
        ));
        assert!(!enabled("paused", "jailed", Value::Null, "start"));
        for state in [
            "defined", "ready", "running", "paused", "stopped", "failed", "unknown",
        ] {
            assert_eq!(
                enabled(state, "jailed", Value::Null, "pause"),
                state == "running"
            );
            assert_eq!(
                enabled(state, "jailed", Value::Null, "shutdown"),
                state == "running"
            );
            assert_eq!(
                enabled(state, "jailed", Value::Null, "resume"),
                state == "paused"
            );
        }
        assert!(enabled("failed", "jailed", Value::Null, "stop"));
        let job = controls(
            &json!({"state":"stopped","spec":{"kind":"job","security":{"mode":"trusted"}}}),
            &Value::Null,
        );
        let job_enabled = |action: &str| job.iter().find(|(_, c, _)| *c == action).unwrap().2;
        assert!(job_enabled("start") && !job_enabled("prepare") && !job_enabled("launch"));
        let external = controls(
            &json!({"state":"running", "spec":{"socket":"/run/external.sock", "security":{"mode":"external"}}}),
            &Value::Null,
        );
        assert!(
            !external
                .iter()
                .find(|(_, command, _)| *command == "stop")
                .unwrap()
                .2
        );
        assert!(
            external
                .iter()
                .find(|(_, command, _)| *command == "shutdown")
                .unwrap()
                .2
        );
    }
    #[test]
    fn network_uuid_takes_precedence_over_another_networks_display_name() {
        let selected = "10000000-0000-4000-8000-000000000001";
        let networks = json!([
            {"id":"10000000-0000-4000-8000-000000000002", "name":selected,"policy":{"mode":"unrestricted"}},
            {"id":selected,"name":"review","policy":{"mode":"firemage-only"}}
        ]);
        let actions = controls(
            &json!({"state":"stopped","spec":{"security":{"mode":"trusted"},"network":{"network":selected}}}),
            &networks,
        );
        assert!(
            !actions
                .iter()
                .find(|(_, action, _)| *action == "launch")
                .unwrap()
                .2
        );
    }
}

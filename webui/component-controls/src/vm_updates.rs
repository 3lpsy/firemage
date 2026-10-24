use dioxus::prelude::*;
use serde_json::Value;

pub fn is_vm_stopped(vm: &Value) -> bool {
    matches!(vm["state"].as_str(), Some("defined" | "stopped" | "failed"))
}

pub fn is_vm_stable(vm: &Value) -> bool {
    !crate::is_vm_shutting_down(vm)
        && (is_vm_stopped(vm)
            || matches!(vm["state"].as_str(), Some("ready" | "running" | "paused")))
}

fn capability<'a>(status: &'a Value, field: &str) -> Option<&'a Value> {
    status["fields"]
        .as_array()?
        .iter()
        .find(|value| value["field"] == field)
}

pub fn is_vm_update_allowed(vm: &Value, status: &Value, field: &str) -> bool {
    if !status["operation"].is_null() || !is_vm_stable(vm) {
        return false;
    }
    is_vm_stopped(vm) || capability(status, field).is_some_and(|value| value["mode"] == "live")
}

#[component]
pub fn VmUpdateHint(
    vm: Value,
    #[props(default)] status: Value,
    field: String,
    #[props(default)] restart: bool,
) -> Element {
    if vm["id"].is_null() {
        return rsx! {};
    }
    let setting = capability(&status, &field);
    let label = if restart {
        "Requires restart"
    } else if is_vm_stopped(&vm) {
        if field == "name" {
            "Applies now"
        } else {
            "Applies on next start"
        }
    } else {
        match setting.and_then(|value| value["mode"].as_str()) {
            Some("live") => "Applies now",
            Some("restart") => "Requires restart",
            Some("unavailable") => "Unavailable for this VM",
            _ => "Checking update support…",
        }
    };
    rsx! {
        p { class: "small muted vm-update-hint", "data-update-field": "{field}",
            "{label}"
            if !restart && let Some(reason) = setting.and_then(|value| value["reason"].as_str()) {
                ". {reason}"
            }
        }
    }
}

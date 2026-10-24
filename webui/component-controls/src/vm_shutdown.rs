use serde_json::Value;

pub fn is_vm_shutting_down(vm: &Value) -> bool {
    vm["shutdown_operation"].is_object()
        && vm["stop_operation"].is_null()
        && matches!(vm["state"].as_str(), Some("running" | "paused" | "unknown"))
}

pub fn vm_status(vm: &Value) -> String {
    if is_vm_shutting_down(vm) {
        "shutting-down".into()
    } else {
        vm["state"].as_str().unwrap_or_default().into()
    }
}

#[cfg(test)]
#[path = "tests/vm_shutdown_tests.rs"]
mod tests;

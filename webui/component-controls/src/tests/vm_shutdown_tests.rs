use super::*;
use serde_json::json;

#[test]
fn graceful_wait_keeps_process_state_and_disables_edits_until_stop_takes_over() {
    let mut vm = json!({"state":"running", "shutdown_operation":{"phase":"unconfirmed"}});
    assert!(is_vm_shutting_down(&vm));
    assert_eq!(vm_status(&vm), "shutting-down");
    assert!(!crate::is_vm_stable(&vm));
    assert!(!crate::is_vm_update_allowed(
        &vm,
        &json!({"fields":[{"field":"name","mode":"live"}]}),
        "name"
    ));
    vm["stop_operation"] = json!({"phase":"queued"});
    vm["state"] = json!("stopping");
    assert!(!is_vm_shutting_down(&vm));
    assert_eq!(vm_status(&vm), "stopping");
    vm["state"] = json!("stopped");
    vm["stop_operation"] = serde_json::Value::Null;
    assert!(!is_vm_shutting_down(&vm));
    assert!(crate::is_vm_stopped(&vm));
}

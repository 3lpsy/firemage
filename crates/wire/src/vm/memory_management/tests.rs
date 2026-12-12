use crate::{VmSpec, vm_changed_fields};
use serde_json::json;

#[test]
fn reclaim_is_opt_in_boot_only_and_does_not_require_a_userspace_agent() {
    let old: VmSpec = serde_json::from_value(json!({"name":"vm"})).unwrap();
    assert!(!old.memory_management.reclaim);
    assert!(
        serde_json::to_value(&old)
            .unwrap()
            .get("memory_management")
            .is_none()
    );
    let mut enabled = old.clone();
    enabled.memory_management.reclaim = true;
    enabled.validate().unwrap();
    assert!(!enabled.is_provisioned());
    let changes = vm_changed_fields(&old, &enabled).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].field, "memory_management");
    assert!(changes[0].requires_restart);
    assert_eq!(vm_changed_fields(&enabled, &old).unwrap(), changes);
    assert!(
        serde_json::from_value::<VmSpec>(json!({"name":"vm", "memory_management":{"typo":true}}))
            .is_err()
    );
}

#[test]
fn external_socket_cannot_request_managed_reclaim() {
    let vm: VmSpec = serde_json::from_value(json!({
        "name":"external", "socket":"/tmp/firecracker.sock", "security":{"mode":"external"},
        "memory_management":{"reclaim":true}
    }))
    .unwrap();
    assert!(
        vm.validate()
            .unwrap_err()
            .to_string()
            .contains("memory reclaim")
    );
}

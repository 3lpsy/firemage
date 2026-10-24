use super::ensure_runnable;
use firemage_wire::{AppliedAction, AppliedResource, ManifestApplied};

#[test]
fn run_mode_refuses_a_pending_vm_before_starting_any() {
    let pending = |key: &str, fields: &[&str]| {
        let mut entry = AppliedResource::new(key, Some(key.into()), AppliedAction::Pending);
        entry.fields = fields.iter().map(|field| field.to_string()).collect();
        entry
    };
    let applied = ManifestApplied {
        vms: vec![
            AppliedResource::new("build", Some("build".into()), AppliedAction::Updated),
            pending("later", &["vcpus"]),
            pending("agent", &["memory_mib", "environment"]),
        ],
        ..Default::default()
    };
    let error = ensure_runnable(&applied, &["build", "agent", "later"]).unwrap_err();
    assert_eq!(
        error.to_string(),
        "VM agent has changes waiting for a restart (memory_mib, environment); stop it and apply again"
    );
    ensure_runnable(&applied, &["build"]).unwrap();
}

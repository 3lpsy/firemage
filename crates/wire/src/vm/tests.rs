use crate::{VmAction, VmKind, VmSpec};
use serde_json::json;

fn spec(value: serde_json::Value) -> VmSpec {
    serde_json::from_value(value).unwrap()
}

#[test]
fn kind_accepts_legacy_names_and_emits_the_new_ones() {
    for (input, kind) in [
        ("job", VmKind::Job),
        ("one-shot", VmKind::Job),
        ("persistent", VmKind::Persistent),
        ("keep-alive", VmKind::Persistent),
    ] {
        assert_eq!(
            serde_json::from_value::<VmKind>(json!(input)).unwrap(),
            kind
        );
    }
    assert_eq!(serde_json::to_value(VmKind::Job).unwrap(), json!("job"));
    assert_eq!(
        serde_json::to_value(VmKind::Persistent).unwrap(),
        json!("persistent")
    );
}

#[test]
fn implied_kind_covers_every_stored_shape_and_normalization_makes_it_explicit() {
    let oci = json!({"kind":"oci","image":"example/runner:stable"});
    let mut legacy_keep_alive =
        spec(json!({"name":"a","rootfs":oci,"workload":{"mode":"keep-alive"}}));
    assert_eq!(legacy_keep_alive.kind(), VmKind::Persistent);
    let legacy_one_shot = spec(
        json!({"name":"b","rootfs":oci,"workload":{"mode":"one-shot","command":["/bin/true"]}}),
    );
    assert_eq!(legacy_one_shot.kind(), VmKind::Job);
    assert_eq!(spec(json!({"name":"c","rootfs":oci})).kind(), VmKind::Job);
    assert_eq!(
        spec(json!({"name":"d","rootfs":{"kind":"local","path":"/disk"}})).kind(),
        VmKind::Persistent
    );
    assert_eq!(
        spec(json!({"name":"e","kind":"persistent","rootfs":oci})).kind(),
        VmKind::Persistent
    );
    legacy_keep_alive.normalize_kind();
    let stored = serde_json::to_value(&legacy_keep_alive).unwrap();
    assert_eq!(stored["kind"], "persistent");
    assert!(
        stored.get("workload").is_none(),
        "empty workload is dropped"
    );
    let mut with_command = legacy_one_shot.clone();
    with_command.normalize_kind();
    let stored = serde_json::to_value(&with_command).unwrap();
    assert_eq!(stored["kind"], "job");
    assert_eq!(stored["workload"], json!({"command":["/bin/true"]}));
}

#[test]
fn seed_init_is_required_for_persistent_oci_guests_and_command_overrides() {
    let oci = json!({"kind":"oci","image":"example/runner:stable"});
    assert!(!spec(json!({"name":"a","rootfs":oci})).is_seed_init_required());
    assert!(spec(json!({"name":"b","kind":"persistent","rootfs":oci})).is_seed_init_required());
    assert!(
        spec(json!({"name":"c","kind":"job","rootfs":oci,"workload":{"command":["/bin/true"]}}))
            .is_seed_init_required()
    );
    assert!(
        !spec(json!({"name":"d","kind":"persistent","rootfs":{"kind":"local","path":"/disk"}}))
            .is_seed_init_required()
    );
}

#[test]
fn jobs_require_a_managed_vm_and_start_parses_with_or_without_overrides() {
    let external = spec(json!({
        "name":"ext","kind":"job","security":{"mode":"external"},"socket":"/run/fc.sock"
    }));
    assert!(
        external
            .validate()
            .unwrap_err()
            .to_string()
            .contains("Job VMs")
    );
    assert!(matches!(
        serde_json::from_value::<VmAction>(json!({"action":"start"})).unwrap(),
        VmAction::Start { overrides: None }
    ));
    let action: VmAction =
        serde_json::from_value(json!({"action":"start","overrides":{"vcpus":2}})).unwrap();
    assert!(matches!(action, VmAction::Start { overrides: Some(o) } if o.vcpus == Some(2)));
    assert_eq!(
        serde_json::to_value(VmAction::start()).unwrap(),
        json!({"action":"start"})
    );
}

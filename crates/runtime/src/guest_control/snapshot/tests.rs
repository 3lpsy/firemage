use super::*;
use serde_json::json;
#[test]
fn mounted_legacy_and_unowned_snapshots_are_rejected_before_activation() {
    let mut spec: VmSpec = serde_json::from_value(
        json!({"name":"snapshot","rootfs":{"kind":"oci","image":"example/guest:1","size_mib":128}}),
    )
    .unwrap();
    let legacy: Boot = serde_json::from_value(
        json!({"version":1,"pid":null,"process_start":null,"vsock":true,"control":true}),
    )
    .unwrap();
    assert!(ensure_snapshot_mounts(&spec, Some(&legacy)).is_err());
    spec.guest_agent = true;
    assert!(ensure_snapshot_mounts(&spec, Some(&legacy)).is_ok());
    spec.mounts =
        serde_json::from_value(json!([{"mount_id":"project","guest_path":"/workspace"}])).unwrap();
    assert!(ensure_snapshot_mounts(&spec, None).is_err());
    assert!(ensure_snapshot_mounts(&spec, Some(&legacy)).is_err());
    let token = uuid::Uuid::new_v4().to_string();
    let mut value = json!({"version":2,"pid":null,"process_start":null,"vsock":true,"control":true,"status":{"generation":1,"mounts":[{"generation":1,"config":{"attachment":spec.mounts[0],"limits":firemage_mount_types::Limits::default(),"ignore":[]}}],"freezer":true,"terminal":false,"terminal_available":false,"missing":[]},"mount_run":{"run_token":token,"phase":"suspended","control_version":2,"boot_bindings":[],"freeze_owner":uuid::Uuid::new_v4().to_string()}});
    let record: Boot = serde_json::from_value(value.clone()).unwrap();
    ensure_snapshot_mounts(&spec, Some(&record)).unwrap();
    spec.mounts[0].startup = firemage_mount_types::MountStartup::Blocking;
    ensure_snapshot_mounts(&spec, Some(&record)).unwrap();
    spec.mounts[0].guest_path = "/different".into();
    assert!(ensure_snapshot_mounts(&spec, Some(&record)).is_err());
    value["mount_run"]["phase"] = json!("active");
    value["mount_run"]["freeze_owner"] = serde_json::Value::Null;
    assert!(ensure_snapshot_mounts(&spec, Some(&serde_json::from_value(value).unwrap())).is_err());
}

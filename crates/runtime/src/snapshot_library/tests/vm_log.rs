use crate::Runtime;
use firemage_wire_vm_log::{VmLogLevel, VmLogSource};
use serde_json::json;

#[tokio::test]
async fn a_refused_capture_reaches_the_vm_log_as_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "capturer".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &owner,
            serde_json::from_value(json!({"name":"not-paused"})).unwrap(),
        )
        .await
        .unwrap();
    let (_guard, routed) = firemage_vm_log_layer::testing::record();
    let error = runtime
        .save_snapshot(&owner, &vm.id, "before-upgrade")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("pause the VM"), "{error:#}");
    let record = routed
        .records()
        .into_iter()
        .find(|(id, record)| id.as_str() == vm.id && record.message == "snapshot capture refused")
        .unwrap()
        .1;
    assert_eq!(
        (record.source, record.level),
        (VmLogSource::Snapshot, VmLogLevel::Debug)
    );
    assert_eq!(record.fields["snapshot"], "before-upgrade");
}

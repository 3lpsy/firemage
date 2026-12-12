use crate::Runtime;
use firemage_wire_vm_log::{VmLogLevel, VmLogSource};
use serde_json::json;

#[tokio::test]
async fn a_saved_edit_reaches_the_vm_log_as_config() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "editor".into(), None, true, None)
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
            serde_json::from_value(json!({"name":"logged-edit"})).unwrap(),
        )
        .await
        .unwrap();
    let (_guard, routed) = firemage_vm_log_layer::testing::record();
    let mut spec = vm.spec.clone();
    spec.description = Some("renamed".into());
    runtime.update(&owner, &vm.id, spec).await.unwrap();
    let record = routed
        .records()
        .into_iter()
        .find(|(id, record)| id.as_str() == vm.id && record.message == "vm config updated")
        .unwrap()
        .1;
    assert_eq!(
        (record.source, record.level),
        (VmLogSource::Config, VmLogLevel::Info)
    );
    assert_eq!(record.fields["fields"], r#"["description"]"#);
    assert_eq!(record.fields["live"], "false");
}

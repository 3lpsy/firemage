use crate::Runtime;
use serde_json::json;
use std::time::Duration;

// Update and delete take egress-catalog before the VM lock; duplicate must not invert that.
#[tokio::test]
async fn duplicate_does_not_hold_the_vm_lock_while_waiting_for_the_catalog() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &user.id,
            serde_json::from_value(json!({"name":"source"})).unwrap(),
        )
        .await
        .unwrap();
    // Play the part of an in-flight update: catalog held, VM lock next.
    let catalog = runtime.lock("egress-catalog").await;
    let duplicate = tokio::spawn({
        let runtime = runtime.clone();
        let (owner, id) = (user.id.clone(), vm.id.clone());
        async move { runtime.duplicate_vm(&owner, &id, "copy").await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let vm_guard = tokio::time::timeout(Duration::from_secs(2), runtime.lock(&vm.id))
        .await
        .expect("duplicate kept the VM lock while waiting for egress-catalog");
    drop((vm_guard, catalog));
    let copy = tokio::time::timeout(Duration::from_secs(5), duplicate)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(copy.spec.name, "copy");
}

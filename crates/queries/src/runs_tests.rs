use super::*;
use firemage_wire::RunState;
use serde_json::json;

async fn fixture() -> (DatabaseConnection, String, String, String) {
    let db = crate::connect("sqlite::memory:").await.unwrap();
    let owner = crate::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let other = crate::add_user(&db, "other".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let vm = crate::insert_vm(
        &db,
        &owner,
        "job",
        json!({"name":"job","kind":"job"}).to_string(),
        "/tmp/job.sock".into(),
    )
    .await
    .unwrap()
    .id;
    (db, owner, other, vm)
}

#[tokio::test]
async fn runs_number_monotonically_and_resolve_only_by_owner_and_vm() {
    let (db, owner, other, vm) = fixture().await;
    let first = insert_run(&db, &owner, &vm, None).await.unwrap();
    let second = insert_run(&db, &owner, &vm, Some(json!({"vcpus":2}).to_string()))
        .await
        .unwrap();
    assert_eq!((first.number, second.number), (1, 2));
    assert!(
        insert_run(&db, &owner, &vm, Some("{\"bogus\":1}".into()))
            .await
            .is_err()
    );
    let listed = runs(&db, &owner, &vm).await.unwrap();
    assert_eq!(listed.iter().map(|r| r.number).collect::<Vec<_>>(), [2, 1]);
    assert_eq!(run(&db, &owner, &vm, &first.id).await.unwrap().id, first.id);
    let missing = run(&db, &other, &vm, &first.id).await.unwrap_err();
    assert!(missing.is::<crate::NotFound>());
    let other_vm = crate::insert_vm(
        &db,
        &owner,
        "other",
        json!({"name":"other"}).to_string(),
        "/tmp/other.sock".into(),
    )
    .await
    .unwrap();
    assert!(run(&db, &owner, &other_vm.id, &first.id).await.is_err());
    assert!(run(&db, &owner, &vm, "not-a-run-id").await.is_err());
    assert_eq!(
        active_run(&db, &owner, &vm).await.unwrap().unwrap().id,
        second.id
    );
    let finished = set_run_state(
        &db,
        second,
        RunState::Stopped,
        None,
        Some(7),
        Some(crate::now()),
        Some(4096),
    )
    .await
    .unwrap();
    assert_eq!((finished.exit_code, finished.disk_bytes), (Some(7), 4096));
    set_run_state(
        &db,
        first.clone(),
        RunState::Failed,
        Some("boom".into()),
        None,
        Some(crate::now()),
        None,
    )
    .await
    .unwrap();
    assert!(active_run(&db, &owner, &vm).await.unwrap().is_none());
    let view = run_view(finished);
    assert_eq!((view.number, view.state), (2, RunState::Stopped));
    assert_eq!(view.overrides.unwrap().vcpus, Some(2));
}

#[tokio::test]
async fn delete_runs_ignores_ids_of_another_vm_or_owner() {
    let (db, owner, other, vm) = fixture().await;
    let mine = insert_run(&db, &owner, &vm, None).await.unwrap();
    let other_vm = crate::insert_vm(
        &db,
        &owner,
        "other",
        json!({"name":"other"}).to_string(),
        "/tmp/other.sock".into(),
    )
    .await
    .unwrap();
    let theirs = insert_run(&db, &owner, &other_vm.id, None).await.unwrap();
    assert_eq!(
        delete_runs(&db, &other, &vm, std::slice::from_ref(&mine.id))
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        delete_runs(&db, &owner, &vm, &[mine.id.clone(), theirs.id.clone()])
            .await
            .unwrap(),
        1
    );
    assert!(run(&db, &owner, &other_vm.id, &theirs.id).await.is_ok());
    delete_vm_runs(&db, &owner, &other_vm.id).await.unwrap();
    assert!(runs(&db, &owner, &other_vm.id).await.unwrap().is_empty());
}

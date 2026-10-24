use crate::Runtime;

#[tokio::test]
async fn attachment_edit_rejects_a_concurrent_spec_change() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "attachment-editor".into(), None, true, None)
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
            serde_json::from_value(serde_json::json!({"name": "before-edit"})).unwrap(),
        )
        .await
        .unwrap();
    let guard = runtime.lock("managed-identities").await;
    let (loaded, ready) = tokio::sync::oneshot::channel();
    let update = tokio::spawn({
        let (runtime, owner, id) = (runtime.clone(), owner.clone(), vm.id.clone());
        async move {
            runtime
                .edit_attachments(&owner, &id, move |_| {
                    loaded.send(()).unwrap();
                    Ok(())
                })
                .await
        }
    });
    ready.await.unwrap();
    // Commit another editor's value after the attachment editor captured its base spec.
    let row = firemage_queries::vm(&runtime.db, &owner, &vm.id)
        .await
        .unwrap();
    let mut changed = vm.spec;
    changed.name = "concurrent-edit".into();
    firemage_queries::update_vm_spec(
        &runtime.db,
        row,
        changed.name.clone(),
        serde_json::to_string(&changed).unwrap(),
    )
    .await
    .unwrap();
    drop(guard);
    let error = update.await.unwrap().unwrap_err();
    assert!(error.downcast_ref::<crate::VmRevisionConflict>().is_some());
    assert_eq!(
        firemage_queries::vm(&runtime.db, &owner, &vm.id)
            .await
            .unwrap()
            .name,
        "concurrent-edit"
    );
}

use super::*;

#[tokio::test]
async fn stopped_vm_lists_stored_bindings_and_says_why_they_wait() {
    let (_directory, runtime, owner, identity, vms) = fixture_with_mode(UnlockMode::Managed).await;
    let vm = &vms[0];
    assert_eq!(vm.state, "defined");
    let current = runtime.vm_identity_bindings(&owner, &vm.id).await.unwrap();
    assert_eq!(current.revision, 1);
    let [binding] = current.bindings.as_slice() else {
        panic!("one stored binding: {current:?}");
    };
    assert_eq!(binding.input.identity_id, identity.id);
    assert_eq!(binding.status, IdentityStatus::Unavailable);
    assert_eq!(
        binding.status_detail.as_deref(),
        Some(super::super::bindings::VM_NOT_RUNNING)
    );
}

#[tokio::test]
async fn missing_vm_is_not_found() {
    let (_directory, runtime, owner, _identity, _vms) = fixture().await;
    let missing = uuid::Uuid::new_v4().to_string();
    let error = runtime
        .vm_identity_bindings(&owner, &missing)
        .await
        .unwrap_err();
    assert!(
        error.downcast_ref::<firemage_queries::NotFound>().is_some(),
        "{error}"
    );
}

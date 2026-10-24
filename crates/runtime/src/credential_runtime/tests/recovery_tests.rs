use super::*;
use crate::credential_runtime::state::UnlockLease;
use std::time::{Duration, Instant};

async fn lease(
    runtime: &crate::Runtime,
    vm: &firemage_orm::vms::Model,
    identity: &str,
) -> anyhow::Result<Option<UnlockLease>> {
    let _catalog = runtime.lock("managed-identities").await;
    runtime.credential_unlock_lease(vm, identity, None).await
}

#[tokio::test]
async fn managed_lock_survives_same_run_teardown_and_runtime_replacement() {
    let (_directory, runtime, owner, identity, mut vms) =
        fixture_with_mode(UnlockMode::Managed).await;
    lease_tests::running(&runtime, &mut vms).await;
    runtime
        .lock_managed_identity(
            &owner,
            &identity.id,
            IdentityLock {
                vm_ids: vec![vms[0].id.clone()],
            },
        )
        .await
        .unwrap();
    assert!(
        lease(&runtime, &vms[0], &identity.id)
            .await
            .unwrap_err()
            .to_string()
            .contains("locked")
    );
    // Pause and shutdown both call this teardown while the VM process can survive.
    runtime.credentials_vm_stopped(&vms[0].id).await;
    assert!(
        lease(&runtime, &vms[0], &identity.id)
            .await
            .unwrap_err()
            .to_string()
            .contains("locked")
    );
    let recovered = crate::Runtime::new(runtime.db.clone(), runtime.config.clone());
    assert!(
        lease(&recovered, &vms[0], &identity.id)
            .await
            .unwrap_err()
            .to_string()
            .contains("locked")
    );
    assert!(
        lease(&recovered, &vms[1], &identity.id)
            .await
            .unwrap()
            .is_none()
    );

    firemage_queries::set_process(
        &runtime.db,
        &vms[0].id,
        vms[0].pid.unwrap(),
        "new-boot:1".into(),
    )
    .await
    .unwrap();
    let next = firemage_queries::vm(&runtime.db, &owner, &vms[0].id)
        .await
        .unwrap();
    assert!(
        lease(&recovered, &next, &identity.id)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn managed_deadline_survives_same_run_teardown_and_runtime_replacement() {
    let (_directory, runtime, owner, identity, mut vms) =
        fixture_with_mode(UnlockMode::Managed).await;
    lease_tests::running(&runtime, &mut vms).await;
    let deadline = Instant::now() + Duration::from_secs(1);
    let original = {
        let _catalog = runtime.lock("managed-identities").await;
        runtime
            .register_credential_unlock(&owner, &identity.id, &vms[..1], Some(deadline))
            .await
            .unwrap()
            .remove(0)
    };
    runtime.credentials_vm_stopped(&vms[0].id).await;
    let resumed = lease(&runtime, &vms[0], &identity.id)
        .await
        .unwrap()
        .expect("resumed run retains its deadline");
    assert_eq!(resumed.token, original.token);
    assert!(resumed.expires_at.unwrap() <= deadline);
    runtime.credentials_vm_stopped(&vms[0].id).await;
    let recovered = crate::Runtime::new(runtime.db.clone(), runtime.config.clone());
    let recovered_lease = lease(&recovered, &vms[0], &identity.id)
        .await
        .unwrap()
        .expect("adopted run retains its deadline");
    assert_eq!(recovered_lease.token, original.token);
    assert!(recovered_lease.expires_at.unwrap() <= deadline);

    let worker = attach(&recovered, &vms[0], &identity).await;
    worker.allow_stop();
    {
        let key = (vms[0].id.clone(), identity.id.clone(), true);
        let mut active = recovered.credential_runtime.active.lock().await;
        let active = active.get_mut(&key).unwrap();
        active.process_start = vms[0].process_start.clone().unwrap();
        active.unlock_token = Some(recovered_lease.token.clone());
        active.expires_at = recovered_lease.expires_at;
        recovered
            .credential_runtime
            .ensure_active_unlock(active)
            .await
            .unwrap();
    }
    tokio::time::sleep_until((deadline + Duration::from_millis(10)).into()).await;
    assert!(lease(&recovered, &vms[0], &identity.id).await.is_err());
    let restarted = crate::Runtime::new(runtime.db.clone(), runtime.config.clone());
    assert!(
        lease(&restarted, &vms[0], &identity.id)
            .await
            .unwrap_err()
            .to_string()
            .contains("expired")
    );
}

#[tokio::test]
async fn explicit_indefinite_unlock_and_manual_relocking_keep_their_semantics() {
    let (_directory, runtime, owner, identity, mut vms) =
        fixture_with_mode(UnlockMode::Managed).await;
    lease_tests::running(&runtime, &mut vms).await;
    let original = {
        let _catalog = runtime.lock("managed-identities").await;
        runtime
            .register_credential_unlock(&owner, &identity.id, &vms[..1], None)
            .await
            .unwrap()
            .remove(0)
    };
    runtime.credentials_vm_stopped(&vms[0].id).await;
    let recovered = crate::Runtime::new(runtime.db.clone(), runtime.config.clone());
    let restored = lease(&recovered, &vms[0], &identity.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(restored.token, original.token);
    assert!(restored.expires_at.is_none());
    let manual = insert_identity(&runtime, &owner, "manual").await;
    let spec = serde_json::from_str(&vms[0].spec).unwrap();
    let result = recovered
        .activate_credential(
            &vms[0],
            &spec,
            crate::credential_runtime::launch::Activation {
                id: &manual.id,
                strict: true,
                revision: 1,
                bindings: vec![],
                unlocked: None,
            },
        )
        .await
        .unwrap();
    assert!(
        result.is_none(),
        "manual material still requires an explicit unlock"
    );
}

#[tokio::test]
async fn restriction_updates_reject_foreign_owners_and_stale_runs_atomically() {
    let (_directory, runtime, owner, identity, mut vms) =
        fixture_with_mode(UnlockMode::Managed).await;
    lease_tests::running(&runtime, &mut vms).await;
    runtime
        .lock_managed_identity(
            &owner,
            &identity.id,
            IdentityLock {
                vm_ids: vec![vms[0].id.clone()],
            },
        )
        .await
        .unwrap();
    let foreign = firemage_queries::add_user(&runtime.db, "foreign".into(), None, true, None)
        .await
        .unwrap();
    assert!(
        firemage_queries::credential_restriction(
            &runtime.db,
            &foreign.id,
            &vms[0].id,
            &identity.id
        )
        .await
        .is_err()
    );
    let updates: Vec<_> = vms
        .iter()
        .map(|vm| firemage_queries::CredentialRestriction {
            vm_id: vm.id.clone(),
            process_start: vm.process_start.clone().unwrap(),
            unlock: Some(firemage_queries::CredentialUnlock {
                token: uuid::Uuid::new_v4().to_string(),
                expires_at_ns: None,
            }),
        })
        .collect();
    assert!(
        firemage_queries::set_credential_restrictions(
            &runtime.db,
            &foreign.id,
            &identity.id,
            &updates
        )
        .await
        .is_err()
    );
    firemage_queries::set_process(
        &runtime.db,
        &vms[1].id,
        vms[1].pid.unwrap(),
        "different-run".into(),
    )
    .await
    .unwrap();
    assert!(
        firemage_queries::set_credential_restrictions(&runtime.db, &owner, &identity.id, &updates)
            .await
            .is_err()
    );
    let recovered = crate::Runtime::new(runtime.db.clone(), runtime.config.clone());
    assert!(
        lease(&recovered, &vms[0], &identity.id)
            .await
            .unwrap_err()
            .to_string()
            .contains("locked")
    );
}

#[tokio::test]
async fn expired_managed_unlock_stays_locked_after_grant_removal_and_runtime_replacement() {
    expired_grant_replacement(true).await;
}

#[tokio::test]
async fn expired_managed_unlock_stays_locked_when_binding_cleanup_precedes_its_timer() {
    expired_grant_replacement(false).await;
}

async fn expired_grant_replacement(reaped: bool) {
    let (_directory, runtime, owner, identity, mut vms) =
        fixture_with_mode(UnlockMode::Managed).await;
    lease_tests::running(&runtime, &mut vms).await;
    let mut catalog = runtime.lock("managed-identities").await;
    let expired = runtime
        .register_credential_unlock(&owner, &identity.id, &vms[..1], Some(Instant::now()))
        .await
        .unwrap()
        .remove(0);
    if reaped {
        drop(catalog);
        runtime
            .expire_credential_unlock(&owner, &vms[0].id, &identity.id, &expired.token)
            .await;
        catalog = runtime.lock("managed-identities").await;
    }
    assert_eq!(
        runtime
            .credential_runtime
            .locked
            .lock()
            .await
            .contains(&(vms[0].id.clone(), identity.id.clone())),
        reaped
    );
    assert!(
        runtime
            .credential_unlock_lease(&vms[0], &identity.id, None)
            .await
            .is_err()
    );

    // Keep the expiry task blocked while exercising the binding transaction used by the API.
    let mut disabled = grant(&identity);
    disabled.enabled = false;
    let removed = if reaped { vec![] } else { vec![disabled] };
    for (revision, bindings) in [(1, removed), (2, vec![grant(&identity)])] {
        firemage_queries::replace_identity_bindings(
            &runtime.db,
            &owner,
            &vms[0].id,
            &IdentityBindingsUpdate { revision, bindings },
        )
        .await
        .unwrap();
    }
    let recovered = crate::Runtime::new(runtime.db.clone(), runtime.config.clone());
    assert!(
        lease(&recovered, &vms[0], &identity.id)
            .await
            .unwrap_err()
            .to_string()
            .contains("locked")
    );
    let spec = serde_json::from_str(&vms[0].spec).unwrap();
    let error = recovered
        .activate_credential(
            &vms[0],
            &spec,
            crate::credential_runtime::launch::Activation {
                id: &identity.id,
                strict: true,
                revision: 3,
                bindings: vec![],
                unlocked: None,
            },
        )
        .await
        .err()
        .expect("managed activation must reject the durable expiry lock");
    assert!(error.is::<crate::credential_runtime::admission::UnlockFailure>());

    // An explicit newer unlock may replace the lock; the old timer cannot revoke it.
    let current = runtime
        .register_credential_unlock(&owner, &identity.id, &vms[..1], None)
        .await
        .unwrap()
        .remove(0);
    drop(catalog);
    runtime
        .expire_credential_unlock(&owner, &vms[0].id, &identity.id, &expired.token)
        .await;
    let reopened = crate::Runtime::new(runtime.db.clone(), runtime.config.clone());
    let restored = lease(&reopened, &vms[0], &identity.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(restored.token, current.token);
    assert!(restored.expires_at.is_none());
}

#[tokio::test]
async fn removing_live_managed_unlocks_still_clears_their_durable_restrictions() {
    for deadline in [None, Some(Instant::now() + Duration::from_secs(3600))] {
        let (_directory, runtime, owner, identity, mut vms) =
            fixture_with_mode(UnlockMode::Managed).await;
        lease_tests::running(&runtime, &mut vms).await;
        {
            let _catalog = runtime.lock("managed-identities").await;
            runtime
                .register_credential_unlock(&owner, &identity.id, &vms[..1], deadline)
                .await
                .unwrap();
        }
        for (revision, bindings) in [(1, vec![]), (2, vec![grant(&identity)])] {
            runtime
                .set_vm_identity_bindings(
                    &owner,
                    &vms[0].id,
                    IdentityBindingsUpdate { revision, bindings },
                )
                .await
                .unwrap();
        }
        assert!(
            lease(&runtime, &vms[0], &identity.id)
                .await
                .unwrap()
                .is_none()
        );
        let recovered = crate::Runtime::new(runtime.db.clone(), runtime.config.clone());
        assert!(
            lease(&recovered, &vms[0], &identity.id)
                .await
                .unwrap()
                .is_none()
        );
    }
}

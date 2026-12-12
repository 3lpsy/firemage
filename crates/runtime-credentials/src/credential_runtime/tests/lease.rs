use super::*;
use crate::credential_runtime::{launch::Activation, state::UnlockLease};
use std::time::{Duration, Instant};

pub(super) async fn running(
    runtime: &crate::fixture::Fixture,
    vms: &mut [firemage_orm::vms::Model],
) {
    let pid = std::process::id() as i32;
    let start = firemage_runtime_process::identity(pid).unwrap();
    for vm in vms {
        firemage_queries::set_process(runtime.db(), &vm.id, pid, start.clone())
            .await
            .unwrap();
        *vm = firemage_queries::vm(runtime.db(), &vm.owner_id, &vm.id)
            .await
            .unwrap();
        *vm = firemage_queries::set_vm_state(runtime.db(), vm.clone(), "running", None, Some(pid))
            .await
            .unwrap();
        runtime
            .credential_runtime
            .runs
            .lock()
            .await
            .insert(vm.id.clone(), tokio_util::sync::CancellationToken::new());
        let spec = serde_json::from_str(&vm.spec).unwrap();
        runtime.record_guest_boot(vm, &spec).await.unwrap();
    }
}

async fn attach_with_lease(
    runtime: &crate::fixture::Fixture,
    vm: &firemage_orm::vms::Model,
    identity: &ManagedIdentity,
) -> TestWorker {
    let lease = runtime
        .credential_unlock_lease(vm, &identity.id, None)
        .await
        .unwrap();
    let worker = attach(runtime, vm, identity).await;
    let mut active = runtime.credential_runtime.active.lock().await;
    let active = active
        .get_mut(&(vm.id.clone(), identity.id.clone(), true))
        .unwrap();
    active.process_start = vm.process_start.clone().unwrap();
    active.expires_at = lease.as_ref().and_then(|lease| lease.expires_at);
    active.unlock_token = lease.map(|lease| lease.token);
    worker
}

#[tokio::test]
async fn worker_crash_and_replacement_keep_the_original_unlock_deadline() {
    let (_directory, runtime, owner, identity, mut vms) = fixture().await;
    running(&runtime, &mut vms).await;
    let deadline = Instant::now() + Duration::from_millis(500);
    let lease = {
        let _catalog = runtime.lock("managed-identities").await;
        runtime
            .register_credential_unlock(&owner, &identity.id, &vms[..1], Some(deadline))
            .await
            .unwrap()
            .remove(0)
    };
    let crashed = attach_with_lease(&runtime, &vms[0], &identity).await;
    crashed.alive.store(false, Ordering::Release);
    crashed.allow_stop();
    runtime.stop_credential_workers(&vms[0].id).await;
    assert_eq!(
        runtime
            .credential_unlock_lease(&vms[0], &identity.id, None)
            .await
            .unwrap()
            .map(|lease| lease.token),
        Some(lease.token)
    );
    let replacement = attach_with_lease(&runtime, &vms[0], &identity).await;
    replacement.allow_stop();
    {
        let key = (vms[0].id.clone(), identity.id.clone(), true);
        let active = runtime
            .credential_runtime
            .active
            .lock()
            .await
            .remove(&key)
            .unwrap();
        assert_eq!(active.expires_at, Some(deadline));
        runtime
            .ensure_credential_publication(&active)
            .await
            .unwrap();
        runtime
            .credential_runtime
            .active
            .lock()
            .await
            .insert(key, active);
    }
    tokio::time::timeout(Duration::from_secs(2), replacement.started.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    assert!(
        runtime
            .credential_runtime
            .locked
            .lock()
            .await
            .contains(&(vms[0].id.clone(), identity.id.clone()))
    );
    let spec = serde_json::from_str(&vms[0].spec).unwrap();
    let error = runtime
        .activate_credential(
            &vms[0],
            &spec,
            Activation {
                id: &identity.id,
                strict: true,
                revision: 1,
                bindings: vec![],
                unlocked: None,
            },
        )
        .await
        .err()
        .unwrap();
    assert!(error.to_string().contains("locked"), "{error:#}");
}

#[tokio::test]
async fn partial_activation_and_canceled_caller_still_expire_all_requested_vms() {
    let (_directory, runtime, owner, identity, mut vms) = fixture().await;
    running(&runtime, &mut vms).await;
    let ready = Arc::new(tokio::sync::Notify::new());
    let task = {
        let (runtime, owner, identity, vms, ready) = (
            runtime.clone(),
            owner.clone(),
            identity.clone(),
            vms.clone(),
            ready.clone(),
        );
        tokio::spawn(async move {
            let catalog = runtime.lock("managed-identities").await;
            runtime
                .register_credential_unlock(
                    &owner,
                    &identity.id,
                    &vms,
                    Some(Instant::now() + Duration::from_millis(150)),
                )
                .await
                .unwrap();
            let first = attach_with_lease(&runtime, &vms[0], &identity).await;
            first.allow_stop();
            drop(catalog);
            ready.notify_one();
            // The second VM never gets a worker, as with a failure after partial activation.
            std::future::pending::<()>().await;
        })
    };
    ready.notified().await;
    task.abort();
    let _ = task.await;
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if runtime.credential_runtime.locked.lock().await.len() == vms.len() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(runtime.credential_runtime.leases.lock().await.is_empty());
    for vm in &vms {
        assert!(
            runtime
                .credential_unlock_lease(vm, &identity.id, None)
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn expired_lease_denies_admission_even_when_catalog_delays_its_reaper() {
    let (_directory, runtime, owner, identity, mut vms) = fixture().await;
    running(&runtime, &mut vms).await;
    let catalog = runtime.lock("managed-identities").await;
    runtime
        .register_credential_unlock(
            &owner,
            &identity.id,
            &vms[..1],
            Some(Instant::now() + Duration::from_secs(60)),
        )
        .await
        .unwrap();
    let worker = attach_with_lease(&runtime, &vms[0], &identity).await;
    worker.allow_stop();
    // Expire in place: a short real deadline could pass before the worker attaches.
    let expired = Some(Instant::now());
    let key = (vms[0].id.clone(), identity.id.clone(), true);
    runtime
        .credential_runtime
        .leases
        .lock()
        .await
        .get_mut(&(key.0.clone(), key.1.clone()))
        .unwrap()
        .expires_at = expired;
    runtime
        .credential_runtime
        .active
        .lock()
        .await
        .get_mut(&key)
        .unwrap()
        .expires_at = expired;
    assert!(runtime.credential_runtime.locked.lock().await.is_empty());
    let error = runtime
        .credential_unlock_lease(&vms[0], &identity.id, None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("expired"));
    let active = runtime
        .credential_runtime
        .active
        .lock()
        .await
        .remove(&key)
        .unwrap();
    assert!(
        runtime
            .ensure_credential_publication(&active)
            .await
            .is_err()
    );
    runtime
        .credential_runtime
        .active
        .lock()
        .await
        .insert(key, active);
    drop(catalog);
}

#[tokio::test]
async fn stale_unlock_cannot_publish_or_expire_a_newer_indefinite_unlock() {
    let (_directory, runtime, owner, identity, mut vms) = fixture().await;
    running(&runtime, &mut vms).await;
    let (old, current): (UnlockLease, UnlockLease) = {
        let _catalog = runtime.lock("managed-identities").await;
        let old = runtime
            .register_credential_unlock(&owner, &identity.id, &vms[..1], Some(Instant::now()))
            .await
            .unwrap()
            .remove(0);
        let current = runtime
            .register_credential_unlock(&owner, &identity.id, &vms[..1], None)
            .await
            .unwrap()
            .remove(0);
        (old, current)
    };
    assert!(old.cancel.is_cancelled());
    let worker = attach_with_lease(&runtime, &vms[0], &identity).await;
    worker.allow_stop();
    runtime
        .expire_credential_unlock(&owner, &vms[0].id, &identity.id, &old.token)
        .await;
    assert!(worker.is_alive());
    assert!(runtime.credential_runtime.locked.lock().await.is_empty());
    assert_eq!(
        runtime
            .credential_unlock_lease(&vms[0], &identity.id, None)
            .await
            .unwrap()
            .map(|lease| lease.token),
        Some(current.token)
    );
    assert!(
        runtime
            .credential_unlock_lease(&vms[0], &identity.id, Some(&old))
            .await
            .is_err()
    );
    let mut active = runtime
        .credential_runtime
        .active
        .lock()
        .await
        .remove(&(vms[0].id.clone(), identity.id.clone(), true))
        .unwrap();
    active.unlock_token = Some(old.token);
    let error = runtime
        .ensure_credential_publication(&active)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("unlock changed"), "{error:#}");
}

#[tokio::test]
async fn authority_changes_preserve_deadlines_until_the_last_grant_is_removed() {
    let (_directory, runtime, owner, identity, mut vms) = fixture().await;
    running(&runtime, &mut vms).await;
    let lease = {
        let _catalog = runtime.lock("managed-identities").await;
        runtime
            .register_credential_unlock(
                &owner,
                &identity.id,
                &vms[..1],
                Some(Instant::now() + Duration::from_secs(60)),
            )
            .await
            .unwrap()
            .remove(0)
    };
    let worker = attach_with_lease(&runtime, &vms[0], &identity).await;
    worker.allow_stop();
    runtime
        .fence_identity(&owner, &identity.id, &[])
        .await
        .unwrap();
    assert_eq!(
        runtime
            .credential_unlock_lease(&vms[0], &identity.id, None)
            .await
            .unwrap()
            .map(|lease| lease.token),
        Some(lease.token.clone())
    );
    let unrelated = insert_identity(&runtime, &owner, "unrelated").await;
    runtime
        .set_vm_identity_bindings(
            &owner,
            &vms[0].id,
            IdentityBindingsUpdate {
                revision: 1,
                bindings: vec![grant(&identity), grant(&unrelated)],
            },
        )
        .await
        .unwrap();
    assert_eq!(
        runtime
            .credential_unlock_lease(&vms[0], &identity.id, None)
            .await
            .unwrap()
            .map(|lease| lease.token),
        Some(lease.token.clone())
    );
    runtime
        .set_vm_identity_bindings(
            &owner,
            &vms[0].id,
            IdentityBindingsUpdate {
                revision: 2,
                bindings: vec![grant(&unrelated)],
            },
        )
        .await
        .unwrap();
    assert!(
        runtime
            .credential_unlock_lease(&vms[0], &identity.id, Some(&lease))
            .await
            .is_err()
    );
    assert!(runtime.credential_runtime.leases.lock().await.is_empty());
    assert!(lease.cancel.is_cancelled());
}

#[tokio::test]
async fn stopped_vm_clears_old_leases_and_does_not_inherit_their_expiry() {
    let (_directory, runtime, owner, identity, mut vms) = fixture().await;
    running(&runtime, &mut vms).await;
    let catalog = runtime.lock("managed-identities").await;
    let old = runtime
        .register_credential_unlock(&owner, &identity.id, &vms[..1], Some(Instant::now()))
        .await
        .unwrap()
        .remove(0);
    runtime.credentials_vm_stopped(&vms[0].id).await;
    assert!(old.cancel.is_cancelled());
    drop(catalog);
    let replacement = attach(&runtime, &vms[0], &identity).await;
    runtime
        .expire_credential_unlock(&owner, &vms[0].id, &identity.id, &old.token)
        .await;
    assert!(replacement.is_alive());
    assert!(runtime.credential_runtime.leases.lock().await.is_empty());
    assert!(runtime.credential_runtime.locked.lock().await.is_empty());
}

#[tokio::test]
async fn slow_worker_reaping_cannot_delay_revocation_of_other_workers() {
    let (_directory, runtime, owner, identity, vms) = fixture().await;
    let first = attach(&runtime, &vms[0], &identity).await;
    let second = attach(&runtime, &vms[1], &identity).await;
    let task = {
        let runtime = runtime.clone();
        tokio::spawn(async move { runtime.fence_identity(&owner, &identity.id, &[]).await })
    };
    tokio::time::timeout(Duration::from_secs(1), async {
        let _first = first.started.acquire().await.unwrap();
        let _second = second.started.acquire().await.unwrap();
    })
    .await
    .expect("all workers must start stopping before any reaper can block the drain");
    task.abort();
    let _ = task.await;
    first.allow_stop();
    second.allow_stop();
    tokio::time::timeout(Duration::from_secs(1), async {
        while first.is_alive() || second.is_alive() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

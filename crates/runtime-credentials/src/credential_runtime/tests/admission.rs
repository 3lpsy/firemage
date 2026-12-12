use super::*;
use crate::credential_runtime::{admission::UnlockFailure, state::UnlockLease};
use std::time::{Duration, Instant};

#[tokio::test]
async fn admission_rejects_changed_or_locked_authority_before_worker_reaping() {
    let (_directory, runtime, owner, identity, vms) = fixture().await;
    let worker = attach(&runtime, &vms[0], &identity).await;
    let key = (vms[0].id.clone(), identity.id.clone());
    let active = runtime.credential_runtime.active.lock().await;
    let active = active.values().next().unwrap();
    runtime
        .credential_runtime
        .ensure_active_unlock(active)
        .await
        .unwrap();
    runtime.credential_runtime.leases.lock().await.insert(
        key.clone(),
        UnlockLease {
            token: "replacement".into(),
            cancel: tokio_util::sync::CancellationToken::new(),
            owner,
            process_start: active.process_start.clone(),
            expires_at: Some(Instant::now() + Duration::from_secs(60)),
        },
    );
    assert_eq!(
        runtime
            .credential_runtime
            .ensure_active_unlock(active)
            .await,
        Err(UnlockFailure::Changed)
    );
    runtime.credential_runtime.locked.lock().await.insert(key);
    assert_eq!(
        runtime
            .credential_runtime
            .ensure_active_unlock(active)
            .await,
        Err(UnlockFailure::Locked)
    );
    assert!(worker.is_alive());
}

#[tokio::test]
async fn admission_checks_independent_deadline_owner_and_vm_process() {
    let (_directory, runtime, owner, identity, vms) = fixture().await;
    let worker = attach(&runtime, &vms[0], &identity).await;
    let key = (vms[0].id.clone(), identity.id.clone());
    let mut active = runtime.credential_runtime.active.lock().await;
    let active = active.values_mut().next().unwrap();
    active.unlock_token = Some("lease".into());
    let mut lease = UnlockLease {
        token: "lease".into(),
        cancel: tokio_util::sync::CancellationToken::new(),
        owner: owner.clone(),
        process_start: active.process_start.clone(),
        expires_at: Some(Instant::now() - Duration::from_secs(1)),
    };
    runtime
        .credential_runtime
        .leases
        .lock()
        .await
        .insert(key.clone(), lease.clone());
    assert_eq!(
        runtime
            .credential_runtime
            .ensure_active_unlock(active)
            .await,
        Err(UnlockFailure::Expired)
    );
    lease.expires_at = Some(Instant::now() + Duration::from_secs(60));
    lease.owner = "another-owner".into();
    runtime
        .credential_runtime
        .leases
        .lock()
        .await
        .insert(key.clone(), lease.clone());
    assert_eq!(
        runtime
            .credential_runtime
            .ensure_active_unlock(active)
            .await,
        Err(UnlockFailure::Changed)
    );
    lease.owner = owner;
    lease.process_start = "another-run".into();
    runtime
        .credential_runtime
        .leases
        .lock()
        .await
        .insert(key.clone(), lease.clone());
    assert_eq!(
        runtime
            .credential_runtime
            .ensure_active_unlock(active)
            .await,
        Err(UnlockFailure::Changed)
    );
    lease.process_start = active.process_start.clone();
    runtime
        .credential_runtime
        .leases
        .lock()
        .await
        .insert(key.clone(), lease);
    runtime
        .credential_runtime
        .ensure_active_unlock(active)
        .await
        .unwrap();
    active.expires_at = Some(Instant::now() - Duration::from_secs(1));
    assert_eq!(
        runtime
            .credential_runtime
            .ensure_active_unlock(active)
            .await,
        Err(UnlockFailure::Expired)
    );
    assert!(worker.is_alive());
}

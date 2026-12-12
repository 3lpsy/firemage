use super::*;
use crate::credential_runtime::state::{Failure, PublishedProjection, UnlockLease};
use std::time::{Duration, Instant};

async fn publish(
    runtime: &crate::fixture::Fixture,
    vm: &mut firemage_orm::vms::Model,
    identity: &ManagedIdentity,
) -> TestWorker {
    let pid = std::process::id() as i32;
    let start = firemage_runtime_process::identity(pid).unwrap();
    firemage_queries::set_process(runtime.db(), &vm.id, pid, start.clone())
        .await
        .unwrap();
    *vm = firemage_queries::vm(runtime.db(), &vm.owner_id, &vm.id)
        .await
        .unwrap();
    *vm = firemage_queries::set_vm_state(runtime.db(), vm.clone(), "running", None, Some(pid))
        .await
        .unwrap();
    let worker = attach(runtime, vm, identity).await;
    let mut active = runtime.credential_runtime.active.lock().await;
    let active = active
        .get_mut(&(vm.id.clone(), identity.id.clone(), true))
        .unwrap();
    active.process_start = start.clone();
    runtime.credential_runtime.projections.lock().await.insert(
        vm.id.clone(),
        Some(PublishedProjection {
            process_start: start,
            revision: active.binding_revision,
            configuration: "guest configuration".into(),
            workers: active
                .bindings
                .iter()
                .map(|binding| (binding.clone(), active.instance.clone()))
                .collect(),
        }),
    );
    worker
}

async fn cache_failure(runtime: &crate::fixture::Fixture, vm: &str, identity: &str) {
    runtime.credential_runtime.failures.lock().await.insert(
        (vm.into(), identity.into(), true),
        Failure {
            projection: false,
            detail: "old capacity failure".into(),
            status: IdentityStatus::WaitingForCapacity,
            next_retry_at: Some(firemage_queries::now() + 5),
        },
    );
}

#[tokio::test]
async fn expired_live_worker_cannot_report_ready_or_authenticate_before_reaping() {
    let (_directory, runtime, owner, identity, mut vms) = fixture().await;
    let vm = &mut vms[0];
    let worker = publish(&runtime, vm, &identity).await;
    assert_eq!(
        runtime
            .vm_identity_bindings(&owner, &vm.id)
            .await
            .unwrap()
            .bindings[0]
            .status,
        IdentityStatus::Ready
    );
    runtime
        .credential_runtime
        .active
        .lock()
        .await
        .get_mut(&(vm.id.clone(), identity.id.clone(), true))
        .unwrap()
        .unlock_token = Some("lease".into());
    runtime.credential_runtime.leases.lock().await.insert(
        (vm.id.clone(), identity.id.clone()),
        UnlockLease {
            token: "lease".into(),
            cancel: tokio_util::sync::CancellationToken::new(),
            owner: owner.clone(),
            process_start: vm.process_start.clone().unwrap(),
            expires_at: Some(Instant::now() - Duration::from_secs(1)),
        },
    );
    cache_failure(&runtime, &vm.id, &identity.id).await;
    let bindings = runtime.vm_identity_bindings(&owner, &vm.id).await.unwrap();
    assert_eq!(bindings.bindings[0].status, IdentityStatus::Locked);
    assert_eq!(
        bindings.bindings[0].status_detail.as_deref(),
        Some("credential unlock expired")
    );
    assert!(bindings.bindings[0].next_retry_at.is_none());
    let error = runtime
        .check_credential_authentication(
            &owner,
            &identity.id,
            &IdentityCheck {
                vm_id: vm.id.clone(),
                binding_alias: identity.alias.clone(),
                authenticate: true,
            },
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("unlock expired"), "{error:#}");
    assert!(worker.is_alive());
    assert_eq!(
        runtime
            .managed_identity(&owner, &identity.id)
            .await
            .unwrap()
            .status,
        IdentityStatus::Locked
    );
    let first_vm = vm.id.clone();
    let second = &mut vms[1];
    let _second_worker = publish(&runtime, second, &identity).await;
    runtime
        .credential_runtime
        .active
        .lock()
        .await
        .get_mut(&(second.id.clone(), identity.id.clone(), true))
        .unwrap()
        .unlock_token = Some("valid-lease".into());
    runtime.credential_runtime.leases.lock().await.insert(
        (second.id.clone(), identity.id.clone()),
        UnlockLease {
            token: "valid-lease".into(),
            cancel: tokio_util::sync::CancellationToken::new(),
            owner: owner.clone(),
            process_start: second.process_start.clone().unwrap(),
            expires_at: Some(Instant::now() + Duration::from_secs(60)),
        },
    );
    assert_eq!(
        runtime
            .managed_identity(&owner, &identity.id)
            .await
            .unwrap()
            .status,
        IdentityStatus::Ready
    );
    assert_eq!(
        runtime
            .vm_identity_bindings(&owner, &first_vm)
            .await
            .unwrap()
            .bindings[0]
            .status,
        IdentityStatus::Locked
    );
}

#[tokio::test]
async fn replaced_unlock_is_unavailable_until_its_worker_is_published() {
    let (_directory, runtime, owner, identity, mut vms) = fixture().await;
    let vm = &mut vms[0];
    let worker = publish(&runtime, vm, &identity).await;
    runtime.credential_runtime.leases.lock().await.insert(
        (vm.id.clone(), identity.id.clone()),
        UnlockLease {
            token: "replacement".into(),
            cancel: tokio_util::sync::CancellationToken::new(),
            owner: owner.clone(),
            process_start: vm.process_start.clone().unwrap(),
            expires_at: Some(Instant::now() + Duration::from_secs(60)),
        },
    );
    cache_failure(&runtime, &vm.id, &identity.id).await;
    let bindings = runtime.vm_identity_bindings(&owner, &vm.id).await.unwrap();
    assert_eq!(bindings.bindings[0].status, IdentityStatus::Unavailable);
    assert_eq!(
        bindings.bindings[0].status_detail.as_deref(),
        Some("credential unlock changed; waiting for its replacement worker")
    );
    assert!(bindings.bindings[0].next_retry_at.is_none());
    assert!(worker.is_alive());
    assert_eq!(
        runtime
            .managed_identity(&owner, &identity.id)
            .await
            .unwrap()
            .status,
        IdentityStatus::Locked
    );
    runtime
        .credential_runtime
        .locked
        .lock()
        .await
        .insert((vm.id.clone(), identity.id.clone()));
    let bindings = runtime.vm_identity_bindings(&owner, &vm.id).await.unwrap();
    assert_eq!(bindings.bindings[0].status, IdentityStatus::Locked);
    assert_eq!(
        bindings.bindings[0].status_detail.as_deref(),
        Some("credential is locked for this VM")
    );
    assert!(bindings.bindings[0].next_retry_at.is_none());
}

use super::state::{Active, Worker};
use firemage_wire::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

mod admission;
mod admission_status;
mod direct_owner;
mod lease;
mod monitor;
mod recovery;
mod stopped_vm;

#[derive(Clone)]
pub(super) struct TestWorker {
    alive: Arc<AtomicBool>,
    started: Arc<tokio::sync::Semaphore>,
    release: Arc<tokio::sync::Semaphore>,
}
impl TestWorker {
    fn new() -> Self {
        Self {
            alive: Arc::new(AtomicBool::new(true)),
            started: Arc::new(tokio::sync::Semaphore::new(0)),
            release: Arc::new(tokio::sync::Semaphore::new(0)),
        }
    }
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
    pub async fn stop(&self) {
        self.started.add_permits(1);
        let _permit = self.release.acquire().await.unwrap();
        self.alive.store(false, Ordering::Release);
    }
    fn allow_stop(&self) {
        self.release.add_permits(16);
    }
}
async fn fixture() -> (
    tempfile::TempDir,
    crate::fixture::Fixture,
    String,
    ManagedIdentity,
    Vec<firemage_orm::vms::Model>,
) {
    fixture_with_mode(UnlockMode::Manual).await
}

async fn fixture_with_mode(
    unlock_mode: UnlockMode,
) -> (
    tempfile::TempDir,
    crate::fixture::Fixture,
    String,
    ManagedIdentity,
    Vec<firemage_orm::vms::Model>,
) {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = crate::fixture::Fixture::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            credential_workers: Some(firemage_config::CredentialWorkerPolicy {
                uid: Some(65534),
                gid: Some(65534),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    let identity = insert_identity_with_mode(&runtime, &owner, "signing", unlock_mode).await;
    let mut vms = Vec::new();
    for name in ["first", "second"] {
        let spec = serde_json::json!({"name":name,"guest_agent":true,"network":{"network":"private","address":"10.1.0.2","mac":"02:00:00:00:00:02"}});
        let vm = firemage_queries::insert_vm(
            runtime.db(),
            &owner,
            name,
            spec.to_string(),
            format!("/tmp/{name}.sock"),
        )
        .await
        .unwrap();
        firemage_queries::replace_identity_bindings(
            runtime.db(),
            &owner,
            &vm.id,
            &IdentityBindingsUpdate {
                revision: 0,
                bindings: vec![grant(&identity)],
            },
        )
        .await
        .unwrap();
        vms.push(vm);
    }
    (directory, runtime, owner, identity, vms)
}
async fn insert_identity(
    runtime: &crate::fixture::Fixture,
    owner: &str,
    alias: &str,
) -> ManagedIdentity {
    insert_identity_with_mode(runtime, owner, alias, UnlockMode::Manual).await
}

async fn insert_identity_with_mode(
    runtime: &crate::fixture::Fixture,
    owner: &str,
    alias: &str,
    unlock_mode: UnlockMode,
) -> ManagedIdentity {
    let id = uuid::Uuid::new_v4().to_string();
    let metadata = IdentityRevision {
        revision: 1,
        format_version: 1,
        algorithm: "ed25519".into(),
        fingerprint: "SHA256:test".into(),
        public_key_digest: "SHA256:canonical".into(),
        unlock_mode,
        created_at: firemage_queries::now(),
        certificate: None,
        public_material: vec![],
    };
    firemage_queries::insert_managed_identity(
        runtime.db(),
        owner,
        firemage_queries::NewManagedIdentity {
            id: &id,
            alias,
            description: "",
            purpose: IdentityPurpose::GitSigning,
            metadata: &metadata,
            ciphertext: "protected".into(),
        },
    )
    .await
    .unwrap();
    runtime.managed_identity(owner, &id).await.unwrap()
}
fn grant(identity: &ManagedIdentity) -> IdentityBindingInput {
    IdentityBindingInput {
        identity_id: identity.id.clone(),
        alias: identity.alias.clone(),
        purpose: identity.purpose,
        enabled: true,
        ssh: None,
        configure_git: false,
    }
}
async fn attach(
    runtime: &crate::fixture::Fixture,
    vm: &firemage_orm::vms::Model,
    identity: &ManagedIdentity,
) -> TestWorker {
    let worker = TestWorker::new();
    let (_, bindings) = firemage_queries::identity_bindings(runtime.db(), &vm.owner_id, &vm.id)
        .await
        .unwrap();
    runtime.credential_runtime.active.lock().await.insert(
        (vm.id.clone(), identity.id.clone(), true),
        Active {
            instance: uuid::Uuid::new_v4().to_string(),
            metadata: identity.clone(),
            owner: vm.owner_id.clone(),
            vm: vm.id.clone(),
            run: Some(uuid::Uuid::new_v4().to_string()),
            process_start: String::new(),
            identity: identity.id.clone(),
            generation: identity.generation,
            require_host_bound: true,
            configuration_hash: String::new(),
            binding_revision: 1,
            trust_generations: Default::default(),
            worker: Worker::Test(worker.clone()),
            bindings: bindings.into_iter().map(|row| row.id).collect(),
            expires_at: None,
            unlock_token: None,
            _vm_log: None,
        },
    );
    worker
}
#[tokio::test]
async fn canceled_lock_still_drains_every_vm_before_authority_is_gone() {
    let (_directory, runtime, owner, identity, vms) = fixture().await;
    let first = attach(&runtime, &vms[0], &identity).await;
    let second = attach(&runtime, &vms[1], &identity).await;
    let task = {
        let runtime = runtime.clone();
        let owner = owner.clone();
        let id = identity.id.clone();
        tokio::spawn(async move {
            runtime
                .lock_managed_identity(&owner, &id, IdentityLock { vm_ids: vec![] })
                .await
        })
    };
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        tokio::select! {_=first.started.acquire()=>{},_=second.started.acquire()=>{}}
    })
    .await
    .unwrap();
    task.abort();
    let _ = task.await;
    first.allow_stop();
    second.allow_stop();
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        while first.is_alive() || second.is_alive() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(
        runtime
            .credential_runtime
            .locked
            .lock()
            .await
            .contains(&(vms[0].id.clone(), identity.id.clone()))
    );
    assert!(
        runtime
            .credential_runtime
            .locked
            .lock()
            .await
            .contains(&(vms[1].id.clone(), identity.id))
    );
}
#[tokio::test]
async fn canceled_first_drain_remains_visible_to_revoke_and_preserves_other_vm() {
    let (_directory, runtime, owner, identity, vms) = fixture().await;
    let first = attach(&runtime, &vms[0], &identity).await;
    let second = attach(&runtime, &vms[1], &identity).await;
    let task = {
        let runtime = runtime.clone();
        let vm = vms[0].id.clone();
        tokio::spawn(async move { runtime.stop_credential_workers(&vm).await })
    };
    let _ = first.started.acquire().await.unwrap();
    task.abort();
    let _ = task.await;
    assert_eq!(runtime.credential_runtime.active.lock().await.len(), 2);
    let revoke = {
        let runtime = runtime.clone();
        let owner = owner.clone();
        let id = identity.id.clone();
        let vm = vms[0].id.clone();
        tokio::spawn(async move { runtime.fence_identity(&owner, &id, &[vm]).await })
    };
    tokio::task::yield_now().await;
    assert!(!revoke.is_finished());
    first.allow_stop();
    revoke.await.unwrap().unwrap();
    assert!(!first.is_alive());
    assert!(second.is_alive());
    assert_eq!(runtime.credential_runtime.active.lock().await.len(), 1);
}
#[tokio::test]
async fn adding_unrelated_grant_keeps_manual_worker_and_binding_identity() {
    let (_directory, runtime, owner, identity, vms) = fixture().await;
    let worker = attach(&runtime, &vms[0], &identity).await;
    let previous = runtime
        .credential_runtime
        .active
        .lock()
        .await
        .values()
        .next()
        .unwrap()
        .bindings
        .clone();
    let unrelated = insert_identity(&runtime, &owner, "other-signing").await;
    let updated = runtime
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
    assert_eq!(updated.revision, 2);
    assert!(worker.is_alive());
    assert_eq!(worker.started.available_permits(), 0);
    let active = runtime.credential_runtime.active.lock().await;
    assert_eq!(active.values().next().unwrap().bindings, previous);
    assert_eq!(active.values().next().unwrap().binding_revision, 2);
}
#[test]
fn tls_authority_hash_ignores_unrelated_rules_and_normalizes_host() {
    let id = uuid::Uuid::new_v4().to_string();
    let policy = |host: &str, extra: bool| -> Option<EgressPolicy> {
        let mut rules = vec![
            serde_json::json!({"host":host,"scheme":"https","client_identity":{"identity_id":id}}),
        ];
        if extra {
            rules.push(serde_json::json!({"host":"unrelated.example","scheme":"https"}));
        }
        Some(serde_json::from_value(serde_json::json!({"http":{"rules":rules}})).unwrap())
    };
    assert_eq!(
        super::loading::tls_configuration_hash(&policy("EXAMPLE.test", false), &id).unwrap(),
        super::loading::tls_configuration_hash(&policy("example.test", true), &id).unwrap()
    );
    assert_ne!(
        super::loading::tls_configuration_hash(&policy("example.test", false), &id).unwrap(),
        super::loading::tls_configuration_hash(&policy("different.test", false), &id).unwrap()
    );
}

#[tokio::test]
async fn stopping_during_launch_prevents_late_publication() {
    let (_directory, runtime, _owner, identity, vms) = fixture().await;
    let vm = vms[0].clone();
    let worker = attach(&runtime, &vm, &identity).await;
    worker.allow_stop();
    let key = (vm.id.clone(), identity.id.clone(), true);
    let active = runtime
        .credential_runtime
        .active
        .lock()
        .await
        .remove(&key)
        .unwrap();
    let token = tokio_util::sync::CancellationToken::new();
    runtime
        .credential_runtime
        .runs
        .lock()
        .await
        .insert(vm.id.clone(), token.clone());
    let state = runtime.lock(&format!("credential-state:{}", vm.id)).await;
    let stop = {
        let runtime = runtime.clone();
        let vm = vm.id.clone();
        tokio::spawn(async move { runtime.credentials_vm_stopped(&vm).await })
    };
    tokio::task::yield_now().await;
    let publish = {
        let runtime = runtime.clone();
        tokio::spawn(async move { runtime.insert_credential_worker(&vm, &token, active).await })
    };
    drop(state);
    stop.await.unwrap();
    assert!(!publish.await.unwrap());
    assert!(!worker.is_alive());
    assert!(runtime.credential_runtime.active.lock().await.is_empty());
}
#[tokio::test]
async fn stopping_credentials_does_not_wait_for_pending_broker_network_cleanup() {
    for with_worker in [false, true] {
        let (_directory, runtime, _owner, identity, vms) = fixture().await;
        let vm = &vms[0];
        runtime.start_egress().await.unwrap();
        let worker = if with_worker {
            let worker = attach(&runtime, vm, &identity).await;
            worker.allow_stop();
            Some(worker)
        } else {
            None
        };
        let token = tokio_util::sync::CancellationToken::new();
        runtime
            .credential_runtime
            .runs
            .lock()
            .await
            .insert(vm.id.clone(), token.clone());
        let ports = runtime.lock(&format!("broker-ports:{}", vm.id)).await;
        tokio::time::timeout(
            std::time::Duration::from_secs(1),
            runtime.credentials_vm_stopped(&vm.id),
        )
        .await
        .expect("credential stop waited for broker network cleanup");
        assert!(token.is_cancelled());
        assert!(worker.is_none_or(|worker| !worker.is_alive()));
        assert!(runtime.credential_runtime.active.lock().await.is_empty());
        drop(ports);
    }
}

#[tokio::test]
async fn metadata_edit_preserves_manual_authority() {
    let (_directory, runtime, owner, identity, vms) = fixture().await;
    let worker = attach(&runtime, &vms[0], &identity).await;
    let updated = runtime
        .update_managed_identity(
            &owner,
            &identity.id,
            IdentityUpdate {
                generation: identity.generation,
                alias: "renamed".into(),
                description: "A label change".into(),
                enabled: true,
            },
        )
        .await
        .unwrap();
    assert!(worker.is_alive());
    assert_eq!(worker.started.available_permits(), 0);
    assert_eq!(
        runtime
            .credential_runtime
            .active
            .lock()
            .await
            .values()
            .next()
            .unwrap()
            .generation,
        updated.generation
    );
}

#[tokio::test]
async fn manual_expiry_does_not_wait_for_catalog_and_old_expiry_keeps_replacement() {
    let (_directory, runtime, _owner, identity, mut vms) = fixture().await;
    let vm = &mut vms[0];
    vm.pid = Some(std::process::id() as i32);
    vm.process_start = Some(firemage_runtime_process::identity(vm.pid.unwrap()).unwrap());
    let old = attach(&runtime, vm, &identity).await;
    old.allow_stop();
    let worker = Worker::Test(old.clone());
    let catalog = runtime.lock("managed-identities").await;
    runtime.observe_credential_worker(
        vm,
        &identity,
        &worker,
        None,
        Some(std::time::Instant::now() + std::time::Duration::from_millis(30)),
        Default::default(),
    );
    let replacement = attach(&runtime, vm, &identity).await;
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        while old.is_alive() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert!(replacement.is_alive());
    drop(catalog);
}

#[tokio::test]
async fn stale_projection_does_not_touch_newer_bindings() {
    let (_directory, runtime, owner, identity, vms) = fixture().await;
    let vm = &vms[0];
    let token = tokio_util::sync::CancellationToken::new();
    let newer = super::state::PublishedProjection {
        process_start: String::new(),
        revision: 2,
        configuration: "newer configuration".into(),
        workers: Default::default(),
    };
    runtime
        .credential_runtime
        .projections
        .lock()
        .await
        .insert(vm.id.clone(), Some(newer.clone()));
    let spec: VmSpec = serde_json::from_str(&vm.spec).unwrap();
    runtime
        .set_vm_identity_bindings(
            &owner,
            &vm.id,
            IdentityBindingsUpdate {
                revision: 1,
                bindings: vec![grant(&identity)],
            },
        )
        .await
        .unwrap();
    runtime
        .publish_credential_access(vm, &spec, 1, token)
        .await
        .unwrap();
    assert_eq!(
        runtime
            .credential_runtime
            .projections
            .lock()
            .await
            .get(&vm.id)
            .unwrap(),
        &Some(newer)
    );
}

#[tokio::test]
async fn guest_credential_readiness_requires_the_current_worker_publication() {
    let (_directory, runtime, owner, identity, vms) = fixture().await;
    let vm = &vms[0];
    let worker = attach(&runtime, vm, &identity).await;
    let key = (vm.id.clone(), identity.id.clone(), true);
    let initial = runtime.vm_identity_bindings(&owner, &vm.id).await.unwrap();
    assert_eq!(initial.bindings[0].status, IdentityStatus::Unavailable);
    assert_eq!(
        initial.bindings[0].status_detail.as_deref(),
        Some("Preparing guest credential access.")
    );
    let binding = initial.bindings[0].id.clone();
    let instance = runtime.credential_runtime.active.lock().await[&key]
        .instance
        .clone();
    let mut published = super::state::PublishedProjection {
        process_start: String::new(),
        revision: 1,
        configuration: "guest configuration".into(),
        workers: [(binding.clone(), instance)].into_iter().collect(),
    };
    runtime
        .credential_runtime
        .projections
        .lock()
        .await
        .insert(vm.id.clone(), Some(published.clone()));
    assert_eq!(
        runtime
            .vm_identity_bindings(&owner, &vm.id)
            .await
            .unwrap()
            .bindings[0]
            .status,
        IdentityStatus::Ready
    );

    // Rotation or crash recovery can preserve binding revision and every public projection byte.
    worker.allow_stop();
    worker.stop().await;
    attach(&runtime, vm, &identity).await;
    assert_eq!(
        runtime
            .vm_identity_bindings(&owner, &vm.id)
            .await
            .unwrap()
            .bindings[0]
            .status,
        IdentityStatus::Unavailable
    );
    let instance = runtime.credential_runtime.active.lock().await[&key]
        .instance
        .clone();
    published.workers.insert(binding.clone(), instance);
    runtime
        .credential_runtime
        .projections
        .lock()
        .await
        .insert(vm.id.clone(), Some(published.clone()));
    assert_eq!(
        runtime
            .vm_identity_bindings(&owner, &vm.id)
            .await
            .unwrap()
            .bindings[0]
            .status,
        IdentityStatus::Ready
    );
    for changed in [0, 1, 2] {
        let mut stale = published.clone();
        match changed {
            0 => stale.process_start = "previous VM run".into(),
            1 => stale.revision += 1,
            _ => {
                stale.workers.remove(&binding);
            }
        }
        runtime
            .credential_runtime
            .projections
            .lock()
            .await
            .insert(vm.id.clone(), Some(stale));
        assert_eq!(
            runtime
                .vm_identity_bindings(&owner, &vm.id)
                .await
                .unwrap()
                .bindings[0]
                .status,
            IdentityStatus::Unavailable
        );
    }
}

#[tokio::test]
async fn incomplete_and_recovered_empty_projections_retain_cleanup_evidence() {
    use super::{projection_cache::ProjectionUpdate, state::PublishedProjection};
    let (_directory, runtime, owner, identity, mut vms) = fixture().await;
    let vm = &mut vms[0];
    let worker = attach(&runtime, vm, &identity).await;
    let binding = runtime
        .vm_identity_bindings(&owner, &vm.id)
        .await
        .unwrap()
        .bindings[0]
        .id
        .clone();
    let instance = runtime
        .credential_runtime
        .active
        .lock()
        .await
        .values()
        .next()
        .unwrap()
        .instance
        .clone();
    let mut desired = PublishedProjection {
        process_start: String::new(),
        revision: 1,
        configuration: "old projection".into(),
        workers: [(binding, instance)].into_iter().collect(),
    };
    runtime
        .credential_runtime
        .projections
        .lock()
        .await
        .insert(vm.id.clone(), Some(desired.clone()));
    desired.configuration = "changed tunnel".into();
    assert_eq!(
        runtime
            .ensure_credential_projection_pending(&vm.id, &desired)
            .await,
        ProjectionUpdate::Pending
    );
    assert_eq!(
        runtime
            .vm_identity_bindings(&owner, &vm.id)
            .await
            .unwrap()
            .bindings[0]
            .status,
        IdentityStatus::Unavailable
    );
    assert_eq!(
        runtime
            .credential_runtime
            .projections
            .lock()
            .await
            .get(&vm.id),
        Some(&None)
    );
    worker.allow_stop();
    runtime
        .set_vm_identity_bindings(
            &owner,
            &vm.id,
            IdentityBindingsUpdate {
                revision: 1,
                bindings: vec![],
            },
        )
        .await
        .unwrap();
    assert!(
        runtime
            .is_credential_projection_reconciliation_needed(vm, 2)
            .await
    );

    // A daemon restart loses memory, but the binding revision still requires guest cleanup.
    runtime.credential_runtime.projections.lock().await.clear();
    assert!(
        !runtime
            .is_credential_projection_reconciliation_needed(vm, 2)
            .await
    );
    vm.pid = Some(std::process::id() as i32);
    vm.process_start = Some(firemage_runtime_process::identity(vm.pid.unwrap()).unwrap());
    firemage_queries::set_process(
        runtime.db(),
        &vm.id,
        vm.pid.unwrap(),
        vm.process_start.clone().unwrap(),
    )
    .await
    .unwrap();
    let spec: VmSpec = serde_json::from_str(&vm.spec).unwrap();
    runtime.record_guest_boot(vm, &spec).await.unwrap();
    assert!(
        !runtime
            .is_credential_projection_reconciliation_needed(vm, 0)
            .await
    );
    assert!(
        runtime
            .is_credential_projection_reconciliation_needed(vm, 2)
            .await
    );
    desired.process_start = vm.process_start.clone().unwrap();
    desired.revision = 2;
    desired.configuration = "empty projection".into();
    desired.workers.clear();
    assert_eq!(
        runtime
            .ensure_credential_projection_pending(&vm.id, &desired)
            .await,
        ProjectionUpdate::Pending
    );
    runtime
        .credential_runtime
        .projections
        .lock()
        .await
        .insert(vm.id.clone(), Some(desired.clone()));
    assert_eq!(
        runtime
            .ensure_credential_projection_pending(&vm.id, &desired)
            .await,
        ProjectionUpdate::Unchanged
    );
}

#[tokio::test]
async fn credential_grant_rejects_legacy_hardware_broker_collision_before_revocation() {
    let (_directory, runtime, owner, identity, vms) = fixture().await;
    let worker = attach(&runtime, &vms[0], &identity).await;
    firemage_queries::update_vm_hardware(
        runtime.db(),
        &owner,
        &vms[0].id,
        &HardwareUpdate {
            revision: 0,
            desired: HardwareGrants::default(),
        },
        &HardwareEndpoints {
            usbmuxd: Some(firemage_network_types::CREDENTIAL_BROKER_PORT),
            bluetooth: None,
        },
        true,
    )
    .await
    .unwrap();
    let error = runtime
        .set_vm_identity_bindings(
            &owner,
            &vms[0].id,
            IdentityBindingsUpdate {
                revision: 1,
                bindings: vec![grant(&identity)],
            },
        )
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("hardware reservation on credential broker port"),
        "{error:#}"
    );
    assert!(worker.is_alive());
    assert_eq!(
        firemage_queries::identity_bindings(runtime.db(), &owner, &vms[0].id)
            .await
            .unwrap()
            .0,
        1
    );
    worker.allow_stop();
}

#[tokio::test]
async fn credential_lifecycle_reaches_the_vms_log() {
    let (_directory, runtime, _owner, _identity, vms) = fixture().await;
    let (_guard, recorded) = firemage_vm_log_layer::testing::record();
    runtime.credentials_vm_started(&vms[0]).await;
    runtime.credentials_vm_stopped(&vms[0].id).await;
    let credentials = firemage_vm_log_layer::VmLogSource::Credentials;
    assert_eq!(
        recorded.for_vm(&vms[0].id),
        vec![
            (credentials, "credentials started".into()),
            (credentials, "credentials stopped".into())
        ]
    );
    assert!(recorded.for_vm(&vms[1].id).is_empty());
}

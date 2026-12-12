use super::*;
use crate::credential_runtime::launch::Activation;
use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};

#[tokio::test]
async fn direct_credentials_require_retained_local_authority_and_an_inert_owner() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::ensure_direct_owner(&db).await.unwrap();
    let mut runtime = crate::fixture::Fixture::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let ordinary = runtime.clone();
    let identity = insert_identity(&runtime, &owner.id, "signing").await;
    let spec: VmSpec = serde_json::from_value(serde_json::json!({
        "name":"direct", "guest_agent":true,
        "network":{"network":"private","address":"10.1.0.2","mac":"02:00:00:00:00:02"}
    }))
    .unwrap();
    let vm = firemage_queries::insert_vm(
        runtime.db(),
        &owner.id,
        &spec.name,
        serde_json::to_string(&spec).unwrap(),
        directory.path().join("vmm.sock").to_str().unwrap().into(),
    )
    .await
    .unwrap();
    let pid = std::process::id() as i32;
    let start = firemage_runtime_process::identity(pid).unwrap();
    firemage_queries::set_process(runtime.db(), &vm.id, pid, start.clone())
        .await
        .unwrap();
    let vm = firemage_queries::vm(runtime.db(), &owner.id, &vm.id)
        .await
        .unwrap();
    let vm = firemage_queries::set_vm_state(runtime.db(), vm, "running", None, Some(pid))
        .await
        .unwrap();
    firemage_queries::replace_identity_bindings(
        runtime.db(),
        &owner.id,
        &vm.id,
        &IdentityBindingsUpdate {
            revision: 0,
            bindings: vec![grant(&identity)],
        },
    )
    .await
    .unwrap();
    let activation = || Activation {
        id: &identity.id,
        strict: true,
        revision: 1,
        bindings: vec![],
        unlocked: None,
    };
    assert!(
        ordinary
            .activate_credential(&vm, &spec, activation())
            .await
            .is_err()
    );
    let lock = firemage_runtime_host::DataDirectoryLock::new(
        std::fs::File::create(directory.path().join("server.lock")).unwrap(),
    );
    lock.file().try_lock().unwrap();
    runtime
        .authorize_locked_resource_owner(&owner.id, &lock)
        .await
        .unwrap();
    // Manual material remains locked; owner authorization must nevertheless admit activation.
    assert!(
        runtime
            .activate_credential(&vm, &spec, activation())
            .await
            .unwrap()
            .is_none()
    );
    let worker = attach(&runtime, &vm, &identity).await;
    worker.allow_stop();
    let mut active = runtime
        .credential_runtime
        .active
        .lock()
        .await
        .remove(&(vm.id.clone(), identity.id.clone(), true))
        .unwrap();
    active.process_start = start;
    runtime
        .ensure_credential_publication(&active)
        .await
        .unwrap();
    assert!(
        ordinary
            .ensure_credential_publication(&active)
            .await
            .is_err()
    );

    let authority = runtime.host.resource_owner_authority().unwrap();
    let connector = crate::credential_runtime::tls::Connector {
        db: runtime.db().clone(),
        authority: authority.clone(),
        state: runtime.credential_runtime.clone(),
    };
    let relay = crate::credential_runtime::relay::Relay {
        vm: vm.id,
        owner: owner.id.clone(),
        run: None,
        revision: 1,
        process_start: active.process_start.clone(),
        db: runtime.db().clone(),
        authority,
        state: runtime.credential_runtime.clone(),
        cancel: Default::default(),
    };
    drop(lock);
    connector.authority.ensure(&owner.id).await.unwrap();
    relay.authority.ensure(&owner.id).await.unwrap();
    assert!(
        ordinary
            .host
            .resource_owner_authority()
            .unwrap()
            .ensure(&owner.id)
            .await
            .is_err()
    );
    assert!(
        std::fs::File::open(directory.path().join("server.lock"))
            .unwrap()
            .try_lock()
            .is_err()
    );
    let row = firemage_queries::user(runtime.db(), &owner.id)
        .await
        .unwrap();
    assert!(row.disabled && !row.admin && row.password_hash.is_none());
    let mut changed = row.into_active_model();
    changed.disabled = Set(false);
    changed.update(runtime.db()).await.unwrap();
    assert!(connector.authority.ensure(&owner.id).await.is_err());
    assert!(relay.authority.ensure(&owner.id).await.is_err());
}

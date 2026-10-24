use super::*;
use serde_json::json;
use std::collections::BTreeSet;

async fn fixture() -> (crate::DatabaseConnection, String, String) {
    let db = crate::connect("sqlite::memory:").await.unwrap();
    let owner = crate::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let other = crate::add_user(&db, "other".into(), None, false, None)
        .await
        .unwrap()
        .id;
    (db, owner, other)
}
fn definition() -> firemage_wire::MountDefinition {
    serde_json::from_value(
        json!({"name":"workspace", "source":{"kind":"remote", "endpoint_id":"workstation"}}),
    )
    .unwrap()
}

#[tokio::test]
async fn grants_authorize_direction_and_references_roll_back_with_failed_vm_insert() {
    let (db, owner, other) = fixture().await;
    let mount = insert_mount(&db, &owner, &definition(), "remote:test")
        .await
        .unwrap();
    assert!(mount_for_use(&db, &other, &mount.id, false).await.is_err());
    set_mount_grant(
        &db,
        &owner,
        &mount.id,
        &firemage_wire::MountGrant {
            user_id: other.clone(),
            write: false,
        },
    )
    .await
    .unwrap();
    assert!(mount_for_use(&db, &other, &mount.id, false).await.is_ok());
    assert!(mount_for_use(&db, &other, &mount.id, true).await.is_err());
    let mut spec = json!({"name":"test", "mounts":[{"mount_id":mount.id,"guest_path":"/workspace","direction":"bidirectional"}]});
    assert!(
        crate::insert_vm(
            &db,
            &other,
            "test",
            spec.to_string(),
            "/tmp/mount-test.sock".into()
        )
        .await
        .is_err()
    );
    assert!(crate::vms(&db, Some(&other)).await.unwrap().is_empty());
    assert!(mount_references(&db, &mount.id).await.unwrap().is_empty());
    spec["mounts"][0]["direction"] = "host-to-vm".into();
    let vm = crate::insert_vm(
        &db,
        &other,
        "test",
        spec.to_string(),
        "/tmp/mount-test.sock".into(),
    )
    .await
    .unwrap();
    assert_eq!(mount_references(&db, &mount.id).await.unwrap().len(), 1);
    assert!(delete_mount(&db, &owner, &mount.id).await.is_err());
    revoke_mount_grant(&db, &owner, &mount.id, &other)
        .await
        .unwrap();
    assert!(mount_for_use(&db, &other, &mount.id, false).await.is_err());
    crate::delete_vm(&db, &other, &vm.id).await.unwrap();
    delete_mount(&db, &owner, &mount.id).await.unwrap();
}

#[tokio::test]
async fn revoking_or_downgrading_a_grant_detaches_the_grantee_vms() {
    let (db, owner, other) = fixture().await;
    let mount = insert_mount(&db, &owner, &definition(), "remote:test")
        .await
        .unwrap();
    let grant = |write| firemage_wire::MountGrant {
        user_id: other.clone(),
        write,
    };
    set_mount_grant(&db, &owner, &mount.id, &grant(true))
        .await
        .unwrap();
    let mut vms = Vec::new();
    for direction in ["bidirectional", "host-to-vm"] {
        let spec = json!({"name": direction, "memory_mib": 256, "mounts": [
            {"mount_id": mount.id, "guest_path": "/workspace", "direction": direction}
        ]});
        let socket = format!("/tmp/grantee-{direction}.sock");
        let vm = crate::insert_vm(&db, &other, direction, spec.to_string(), socket)
            .await
            .unwrap();
        vms.push(vm.id);
    }
    let spec = |id: &str| {
        let db = db.clone();
        let (other, id) = (other.clone(), id.to_owned());
        async move {
            let row = crate::vm(&db, &other, &id).await.unwrap();
            serde_json::from_str::<serde_json::Value>(&row.spec).unwrap()
        }
    };
    // A read-only grant keeps host-to-vm attachments and drops the others.
    set_mount_grant(&db, &owner, &mount.id, &grant(false))
        .await
        .unwrap();
    assert_eq!(spec(&vms[0]).await["mounts"], json!([]));
    assert_eq!(spec(&vms[0]).await["memory_mib"], 256);
    assert_eq!(spec(&vms[1]).await["mounts"].as_array().unwrap().len(), 1);
    assert_eq!(mount_references(&db, &mount.id).await.unwrap().len(), 1);
    revoke_mount_grant(&db, &owner, &mount.id, &other)
        .await
        .unwrap();
    assert_eq!(spec(&vms[1]).await["mounts"], json!([]));
    // The owner is no longer blocked by the former grantee's VMs.
    delete_mount(&db, &owner, &mount.id).await.unwrap();
}

#[tokio::test]
async fn owner_checks_and_revision_checks_prevent_catalog_overwrites() {
    let (db, owner, other) = fixture().await;
    let mount = insert_mount(&db, &owner, &definition(), "remote:test")
        .await
        .unwrap();
    let input = firemage_wire::MountUpdate {
        revision: 1,
        definition: definition(),
    };
    let none = BTreeSet::new();
    assert!(
        update_mount(&db, &other, &mount.id, &input, "remote:test", &none)
            .await
            .is_err()
    );
    update_mount(&db, &owner, &mount.id, &input, "remote:test", &none)
        .await
        .unwrap();
    assert!(
        update_mount(&db, &owner, &mount.id, &input, "remote:test", &none)
            .await
            .is_err()
    );
    assert!(
        insert_mount(&db, &other, &definition(), "remote:test")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn updates_require_every_referencing_vm_to_be_verified_stopped() {
    let (db, owner, _) = fixture().await;
    let mount = insert_mount(&db, &owner, &definition(), "remote:test")
        .await
        .unwrap();
    let spec = json!({"name":"user", "mounts":[
        {"mount_id": mount.id, "guest_path": "/workspace", "direction": "bidirectional"}
    ]});
    let vm = crate::insert_vm(
        &db,
        &owner,
        "user",
        spec.to_string(),
        "/tmp/user.sock".into(),
    )
    .await
    .unwrap();
    let input = firemage_wire::MountUpdate {
        revision: 1,
        definition: definition(),
    };
    let unverified = update_mount(
        &db,
        &owner,
        &mount.id,
        &input,
        "remote:test",
        &BTreeSet::new(),
    )
    .await
    .unwrap_err();
    assert!(unverified.to_string().contains("mount attachments changed"));
    let stopped = BTreeSet::from([vm.id]);
    let updated = update_mount(&db, &owner, &mount.id, &input, "remote:test", &stopped)
        .await
        .unwrap();
    assert_eq!(updated.revision, 2);
    assert!(delete_mount(&db, &owner, &mount.id).await.is_err());
}

#[tokio::test]
async fn migration_preserves_existing_users_and_scalar_secrets() {
    use firemage_migrations::{Migrator, MigratorTrait};
    use sea_orm::{EntityTrait, Set};
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    Migrator::up(&db, Some(20)).await.unwrap();
    let user = crate::add_user(&db, "existing".into(), None, true, None)
        .await
        .unwrap();
    firemage_orm::secrets::Entity::insert(firemage_orm::secrets::ActiveModel {
        owner_id: Set(user.id.clone()),
        name: Set("key".into()),
        ciphertext: Set("existing-ciphertext".into()),
        updated_at: Set(0),
        ..Default::default()
    })
    .exec_without_returning(&db)
    .await
    .unwrap();
    Migrator::up(&db, None).await.unwrap();
    assert_eq!(
        crate::secret(&db, &user.id, "key")
            .await
            .unwrap()
            .ciphertext,
        "existing-ciphertext"
    );
    assert_eq!(
        crate::user(&db, &user.id).await.unwrap().username,
        "existing"
    );
    assert!(mounts_owned(&db, &user.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn credential_provider_cannot_resolve_another_owners_secret() {
    let (db, owner, other) = fixture().await;
    crate::put_secret(&db, &owner, "access", "ciphertext".into())
        .await
        .unwrap();
    crate::put_secret(&db, &owner, "secret", "ciphertext".into())
        .await
        .unwrap();
    let input: firemage_wire::CredentialProviderInput = serde_json::from_value(json!({
        "name":"storage", "source":{"kind":"stored-aws", "access_key_secret":"access", "secret_key_secret":"secret"}
    })).unwrap();
    assert!(
        crate::insert_credential_provider(&db, &other, &input)
            .await
            .is_err()
    );
    let provider = crate::insert_credential_provider(&db, &owner, &input)
        .await
        .unwrap();
    assert!(
        crate::credential_provider(&db, &other, &provider.id)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn grants_refuse_the_owner_and_unknown_users() {
    let (db, owner, _) = fixture().await;
    let mount = insert_mount(&db, &owner, &definition(), "remote:test")
        .await
        .unwrap();
    let grant = |user_id: &str| firemage_wire::MountGrant {
        user_id: user_id.into(),
        write: true,
    };
    let error = set_mount_grant(&db, &owner, &mount.id, &grant(&owner))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("owner"), "{error}");
    let missing = uuid::Uuid::new_v4().to_string();
    let error = set_mount_grant(&db, &owner, &mount.id, &grant(&missing))
        .await
        .unwrap_err();
    assert!(error.is::<crate::NotFound>(), "{error}");
    assert!(
        mount_grants(&db, &owner, &mount.id)
            .await
            .unwrap()
            .is_empty()
    );
}

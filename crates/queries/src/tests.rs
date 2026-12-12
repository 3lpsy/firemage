use firemage_migrations::{Migrator, MigratorTrait};
use firemage_orm::{
    credential_restrictions, credentials, managed_binding_sets, managed_identity_bindings,
    vm_run_sequence, vm_runs,
};
use firemage_wire::{IdentityBindingInput, IdentityPurpose, IdentityRevision, UnlockMode};
use sea_orm::{ActiveModelTrait, ConnectOptions, Database, EntityTrait, Set};
use serde_json::json;

#[tokio::test]
async fn populated_m043_upgrade_preserves_identity_state_and_cleans_references()
-> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("upgrade.db").display()
    );
    let mut options = ConnectOptions::new(url.clone());
    options.max_connections(1).sqlx_logging(false);
    let db = Database::connect(options).await?;
    let migrations = Migrator::migrations();
    let baseline = migrations
        .iter()
        .position(|migration| migration.name() == "m043_asset_host_keys")
        .expect("m043 migration");
    let target = migrations
        .iter()
        .position(|migration| migration.name() == "m046_vm_run_sequence")
        .expect("m046 migration");
    Migrator::up(&db, Some(u32::try_from(baseline + 1)?)).await?;

    let owner = crate::add_user(&db, "migration-owner".into(), None, true, None).await?;
    let session_hash = "c".repeat(64);
    // Seeded with m043's columns only, so a later credentials column cannot break the seed.
    let session = credentials::Model {
        id: uuid::Uuid::new_v4().to_string(),
        user_id: owner.id.clone(),
        token_hash: session_hash.clone(),
        kind: "session".into(),
        name: "existing-login".into(),
        expires_at: crate::now() + 3600,
        renewable_until: None,
        scope: "full".into(),
        created_at: None,
    };
    let mut seed: credentials::ActiveModel = session.clone().into();
    seed.renewable_until = sea_orm::ActiveValue::NotSet;
    seed.scope = sea_orm::ActiveValue::NotSet;
    seed.created_at = sea_orm::ActiveValue::NotSet;
    credentials::Entity::insert(seed)
        .exec_without_returning(&db)
        .await?;
    let identity_id = uuid::Uuid::new_v4().to_string();
    let metadata = IdentityRevision {
        revision: 1,
        format_version: 1,
        algorithm: "ed25519".into(),
        fingerprint: "SHA256:migration-fixture".into(),
        public_key_digest: "SHA256:migration-public".into(),
        unlock_mode: UnlockMode::Managed,
        created_at: crate::now(),
        certificate: None,
        public_material: vec![],
    };
    let identity = crate::insert_managed_identity(
        &db,
        &owner.id,
        crate::NewManagedIdentity {
            id: &identity_id,
            alias: "signing",
            description: "Existing credential",
            purpose: IdentityPurpose::GitSigning,
            metadata: &metadata,
            ciphertext: "opaque-migration-fixture".into(),
        },
    )
    .await?;
    let revision = crate::managed_identity_revision(&db, &owner.id, &identity.id, 1).await?;
    let material =
        crate::identity_material(&db, &owner.id, &identity.id, 1, IdentityPurpose::GitSigning)
            .await?;
    let grant = IdentityBindingInput {
        identity_id: identity.id.clone(),
        alias: "signing".into(),
        purpose: IdentityPurpose::GitSigning,
        enabled: true,
        ssh: None,
        configure_git: false,
    };
    let mut vms = Vec::new();
    let mut bindings = Vec::new();
    for name in ["deleted-vm", "retained-vm"] {
        let vm = crate::insert_vm(
            &db,
            &owner.id,
            name,
            json!({"name":name,"kind":"job"}).to_string(),
            format!("/tmp/{name}.sock"),
        )
        .await?;
        // Current binding writes need m045; seed the existing m043 grant through its ORM.
        managed_binding_sets::ActiveModel {
            vm_id: Set(vm.id.clone()),
            owner_id: Set(owner.id.clone()),
            revision: Set(1),
        }
        .insert(&db)
        .await?;
        managed_identity_bindings::ActiveModel {
            id: Set(uuid::Uuid::new_v4().to_string()),
            owner_id: Set(owner.id.clone()),
            vm_id: Set(vm.id.clone()),
            identity_id: Set(identity.id.clone()),
            alias: Set(grant.alias.clone()),
            revision: Set(1),
            spec: Set(serde_json::to_string(&grant)?),
        }
        .insert(&db)
        .await?;
        bindings.push(crate::identity_bindings(&db, &owner.id, &vm.id).await?);
        vms.push(vm);
    }
    // The current run allocator needs m046, so preserve an actual pre-sequence run row.
    let run = vm_runs::ActiveModel {
        id: Set(uuid::Uuid::new_v4().to_string()),
        vm_id: Set(vms[0].id.clone()),
        owner_id: Set(owner.id.clone()),
        number: Set(17),
        state: Set("stopped".into()),
        exit_code: Set(Some(7)),
        error: Set(None),
        started_at: Set(10),
        finished_at: Set(Some(20)),
        overrides: Set(Some(json!({"vcpus":2}).to_string())),
        effective_monitoring: Set(Some(serde_json::to_string(
            &firemage_wire::MonitoringSpec::default(),
        )?)),
        disk_bytes: Set(4096),
        network_rows: Set(0),
        network_bytes: Set(0),
    }
    .insert(&db)
    .await?;

    Migrator::up(&db, Some(u32::try_from(target - baseline)?)).await?;
    assert_eq!(crate::user(&db, &owner.id).await?, owner);
    for (vm, before) in vms.iter().zip(&bindings) {
        assert_eq!(crate::vm(&db, &owner.id, &vm.id).await?, *vm);
        assert_eq!(
            crate::identity_bindings(&db, &owner.id, &vm.id).await?,
            *before
        );
    }
    assert_eq!(crate::run(&db, &owner.id, &vms[0].id, &run.id).await?, run);
    assert_eq!(
        crate::managed_identity(&db, &owner.id, &identity.id).await?,
        identity
    );
    assert_eq!(
        crate::managed_identity_revision(&db, &owner.id, &identity.id, 1).await?,
        revision
    );
    assert_eq!(
        crate::identity_material(&db, &owner.id, &identity.id, 1, IdentityPurpose::GitSigning)
            .await?,
        material
    );
    assert_eq!(
        crate::insert_run(&db, &owner.id, &vms[0].id, None)
            .await?
            .number,
        18
    );

    let locks = vms
        .iter()
        .map(|vm| crate::CredentialRestriction {
            vm_id: vm.id.clone(),
            process_start: String::new(),
            unlock: None,
        })
        .collect::<Vec<_>>();
    crate::set_credential_restrictions(&db, &owner.id, &identity.id, &locks).await?;
    let proof_hash = "a".repeat(64);
    let expires = crate::now() + 300;
    crate::consume_oidc_token(&db, &proof_hash, expires).await?;
    db.close().await?;

    let db = crate::connect(&url).await?;
    assert_eq!(
        crate::authenticate(&db, &session_hash).await?,
        Some((owner.clone(), session))
    );
    assert_eq!(
        crate::consume_oidc_token(&db, &proof_hash, expires)
            .await
            .unwrap_err()
            .to_string(),
        "OIDC identity token was already used"
    );
    crate::consume_oidc_token(&db, &"b".repeat(64), expires).await?;
    assert_eq!(
        credential_restrictions::Entity::find()
            .all(&db)
            .await?
            .len(),
        2
    );

    crate::delete_vm_identity_bindings(&db, &owner.id, &vms[0].id).await?;
    // Explicit locks survive grant removal; parent deletion must perform the cascade.
    assert_eq!(
        credential_restrictions::Entity::find()
            .all(&db)
            .await?
            .len(),
        2
    );
    crate::delete_vm(&db, &owner.id, &vms[0].id).await?;
    let remaining = credential_restrictions::Entity::find().all(&db).await?;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].vm_id, vms[1].id);
    assert!(
        vm_run_sequence::Entity::find_by_id(&vms[0].id)
            .one(&db)
            .await?
            .is_none()
    );
    assert!(crate::runs(&db, &owner.id, &vms[0].id).await?.is_empty());

    crate::delete_vm_identity_bindings(&db, &owner.id, &vms[1].id).await?;
    assert_eq!(
        credential_restrictions::Entity::find().all(&db).await?,
        remaining
    );
    crate::delete_managed_identity(&db, &owner.id, &identity.id).await?;
    assert!(
        credential_restrictions::Entity::find()
            .all(&db)
            .await?
            .is_empty()
    );
    assert_eq!(crate::user(&db, &owner.id).await?, owner);
    assert_eq!(crate::vm(&db, &owner.id, &vms[1].id).await?, vms[1]);
    db.close().await?;
    Ok(())
}

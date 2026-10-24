use super::*;
use firemage_wire::{IdentityPurpose, IdentityRevision, IdentityUpdate, UnlockMode};

async fn fixture() -> (sea_orm::DatabaseConnection, String, String) {
    let db = crate::connect("sqlite::memory:").await.unwrap();
    let owner = crate::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let other = crate::add_user(&db, "other".into(), None, true, None)
        .await
        .unwrap()
        .id;
    (db, owner, other)
}
fn metadata() -> IdentityRevision {
    IdentityRevision {
        revision: 1,
        format_version: 1,
        algorithm: "ed25519".into(),
        fingerprint: "SHA256:test".into(),
        public_key_digest: "SHA256:canonical".into(),
        unlock_mode: UnlockMode::Managed,
        created_at: crate::now(),
        certificate: None,
        public_material: vec![],
    }
}
#[tokio::test]
async fn identity_search_treats_sql_wildcards_as_literal_text() {
    let (db, owner, _) = fixture().await;
    for (alias, description) in [("plain", "ordinary"), ("special", "100%_ready\\key")] {
        insert_managed_identity(
            &db,
            &owner,
            NewManagedIdentity {
                id: &uuid::Uuid::new_v4().to_string(),
                alias,
                description,
                purpose: IdentityPurpose::SshAuth,
                metadata: &metadata(),
                ciphertext: "sealed".into(),
            },
        )
        .await
        .unwrap();
    }
    for search in ["%", "_", "\\", "100%_READY\\key"] {
        let page = managed_identity_page(
            &db,
            &owner,
            &firemage_wire::PageQuery {
                search: search.into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
        assert_eq!(page.total, 1, "search {search:?}");
        assert_eq!(page.items[0].alias, "special");
    }
}
#[tokio::test]
async fn protected_material_is_not_a_generic_secret_and_revisions_are_immutable() {
    let (db, owner, other) = fixture().await;
    let id = uuid::Uuid::new_v4().to_string();
    let meta = metadata();
    insert_managed_identity(
        &db,
        &owner,
        NewManagedIdentity {
            id: &id,
            alias: "forge",
            description: "",
            purpose: IdentityPurpose::SshAuth,
            metadata: &meta,
            ciphertext: "sealed".into(),
        },
    )
    .await
    .unwrap();
    assert!(crate::secrets(&db, &owner).await.unwrap().is_empty());
    assert!(crate::secret(&db, &owner, &id).await.is_err());
    assert!(managed_identity(&db, &other, &id).await.is_err());
    assert!(
        identity_material(&db, &other, &id, 1, IdentityPurpose::SshAuth)
            .await
            .is_err()
    );
    assert!(
        identity_material(&db, &owner, &id, 1, IdentityPurpose::GitSigning)
            .await
            .is_err()
    );
    assert!(
        insert_identity_material(
            &db,
            &owner,
            &id,
            1,
            IdentityPurpose::SshAuth,
            "replacement".into()
        )
        .await
        .is_err()
    );
    crate::put_secret(&db, &owner, &id, "unrelated".into())
        .await
        .unwrap();
    assert_eq!(
        identity_material(&db, &owner, &id, 1, IdentityPurpose::SshAuth)
            .await
            .unwrap()
            .ciphertext,
        "sealed"
    );
}
#[tokio::test]
async fn concurrent_revision_edits_do_not_overwrite_newer_configuration() {
    let (db, owner, _) = fixture().await;
    let id = uuid::Uuid::new_v4().to_string();
    insert_managed_identity(
        &db,
        &owner,
        NewManagedIdentity {
            id: &id,
            alias: "forge",
            description: "",
            purpose: IdentityPurpose::SshAuth,
            metadata: &metadata(),
            ciphertext: "sealed".into(),
        },
    )
    .await
    .unwrap();
    let input = IdentityUpdate {
        generation: 1,
        alias: "forge".into(),
        description: "updated".into(),
        enabled: false,
    };
    update_managed_identity(&db, &owner, &id, &input)
        .await
        .unwrap();
    assert!(
        update_managed_identity(&db, &owner, &id, &input)
            .await
            .unwrap_err()
            .is::<crate::CatalogRevisionConflict>()
    );
    assert_eq!(
        managed_identity(&db, &owner, &id).await.unwrap().generation,
        2
    );
}
#[tokio::test]
async fn public_references_prevent_asset_replacement_and_deletion() {
    let (db, owner, _) = fixture().await;
    let asset = uuid::Uuid::new_v4().to_string();
    crate::insert_file_asset(
        &db,
        firemage_orm::file_assets::Model {
            id: asset.clone(),
            owner_id: owner.clone(),
            alias: "public-key".into(),
            filename: "key.pub".into(),
            storage_name: None,
            size_bytes: 1,
            sha256: "a".repeat(64),
            created_at: 0,
            updated_at: 0,
        },
    )
    .await
    .unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let mut meta = metadata();
    meta.public_material.push(firemage_wire::PublicMaterial {
        asset_id: asset.clone(),
        sha256: "a".repeat(64),
        role: "public_key".into(),
    });
    insert_managed_identity(
        &db,
        &owner,
        NewManagedIdentity {
            id: &id,
            alias: "forge",
            description: "",
            purpose: IdentityPurpose::SshAuth,
            metadata: &meta,
            ciphertext: "sealed".into(),
        },
    )
    .await
    .unwrap();
    assert!(
        crate::replace_file_asset(
            &db,
            &owner,
            &asset,
            crate::ReplacedContent {
                is_active: None,
                host_keys: None,
                authorization: None,
                source: None,
                expected_source: None,
                filename: None,
                storage_name: "new",
                size_bytes: 1,
                sha256: &"b".repeat(64),
                updated_at: 1
            }
        )
        .await
        .unwrap_err()
        .is::<crate::CatalogInUse>()
    );
    assert!(
        crate::delete_file_asset(&db, &owner, &asset)
            .await
            .unwrap_err()
            .is::<crate::CatalogInUse>()
    );
    delete_managed_identity(&db, &owner, &id).await.unwrap();
    crate::delete_file_asset(&db, &owner, &asset).await.unwrap();
}

#[tokio::test]
async fn canonical_key_digest_groups_different_public_encodings() {
    let (db, owner, _) = fixture().await;
    for (alias, purpose, fingerprint) in [
        ("ssh", IdentityPurpose::SshAuth, "SHA256:ssh-wire-encoding"),
        ("tls", IdentityPurpose::HttpsClient, "SHA256:spki-encoding"),
    ] {
        let id = uuid::Uuid::new_v4().to_string();
        let mut meta = metadata();
        meta.fingerprint = fingerprint.into();
        insert_managed_identity(
            &db,
            &owner,
            NewManagedIdentity {
                id: &id,
                alias,
                description: "",
                purpose,
                metadata: &meta,
                ciphertext: "sealed".into(),
            },
        )
        .await
        .unwrap();
    }
    let overview = identity_overview(&db, &owner).await.unwrap();
    assert_eq!(overview.fingerprints.len(), 1);
    assert_eq!(overview.fingerprints["SHA256:canonical"].len(), 2);
}

#[tokio::test]
async fn trust_enrollment_and_audit_commit_or_roll_back_together() {
    use firemage_wire::*;
    let (db, owner, _) = fixture().await;
    let mut trust = ServerTrust {
        id: uuid::Uuid::new_v4().to_string(),
        owner_id: owner.clone(),
        alias: "forge".into(),
        description: String::new(),
        generation: 1,
        configuration: TrustConfiguration::Ssh {
            connection: None,
            host: "git.example.test".into(),
            port: 22,
            mode: SshTrustMode::Tofu,
            upstream_proxy_id: None,
        },
        public_material: vec![],
        fingerprints: vec![],
        status: "pending".into(),
        status_detail: None,
        enrolled_at: None,
        last_observed_at: None,
        observed_fingerprint: None,
        binding_count: 0,
    };
    publish_server_trust(&db, &owner, 0, &trust).await.unwrap();
    let mut event = IdentityEvent {
        id: uuid::Uuid::new_v4().to_string(),
        occurred_at: crate::now(),
        identity_id: None,
        identity_alias: None,
        vm_id: None,
        run_id: None,
        actor_id: Some(owner.clone()),
        purpose: Some(IdentityPurpose::SshAuth),
        generation: 2,
        action: "trust-enrollment".into(),
        outcome: "allowed".into(),
        reason: "first-use".into(),
        message: "Verified SSH host key".into(),
        fingerprint: None,
        remote_user: None,
        host_fingerprint: Some("SHA256:verified".into()),
        require_host_bound: None,
        destination_verified: true,
        duration_ms: 10,
        repeated: 1,
    };
    record_identity_event(&db, &owner, &event).await.unwrap();
    trust.generation = 2;
    trust.fingerprints = vec!["SHA256:verified".into()];
    trust.status = "ready".into();
    assert!(
        publish_server_trust_with_event(&db, &owner, 1, &trust, Some(&event))
            .await
            .is_err()
    );
    assert_eq!(
        server_trust(&db, &owner, &trust.id)
            .await
            .unwrap()
            .generation,
        1
    );
    event.id = uuid::Uuid::new_v4().to_string();
    publish_server_trust_with_event(&db, &owner, 1, &trust, Some(&event))
        .await
        .unwrap();
    assert_eq!(
        server_trust(&db, &owner, &trust.id)
            .await
            .unwrap()
            .generation,
        2
    );
    let page = identity_events_page(&db, &owner, None, None, &PageQuery::default(), None)
        .await
        .unwrap();
    assert!(page.items.iter().any(|row| row.id == event.id));
    let wildcard = PageQuery {
        search: "%".into(),
        ..Default::default()
    };
    assert!(
        server_trust_page(&db, &owner, &wildcard, None)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert!(
        identity_events_page(&db, &owner, None, None, &wildcard, None)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    let search = PageQuery {
        search: "FoRgE".into(),
        ..Default::default()
    };
    assert_eq!(
        server_trust_page(&db, &owner, &search, None)
            .await
            .unwrap()
            .total,
        1
    );
}

#[tokio::test]
async fn replacing_bindings_preserves_only_unchanged_authorities() {
    use firemage_wire::{IdentityBindingInput, IdentityBindingsUpdate};
    let (db, owner, other) = fixture().await;
    let id = uuid::Uuid::new_v4().to_string();
    insert_managed_identity(
        &db,
        &owner,
        NewManagedIdentity {
            id: &id,
            alias: "signing",
            description: "",
            purpose: IdentityPurpose::GitSigning,
            metadata: &metadata(),
            ciphertext: "sealed".into(),
        },
    )
    .await
    .unwrap();
    let vm = crate::insert_vm(
        &db,
        &owner,
        "agent",
        "{\"name\":\"agent\"}".into(),
        "/tmp/credential-test.sock".into(),
    )
    .await
    .unwrap()
    .id;
    let binding = IdentityBindingInput {
        identity_id: id,
        alias: "signing".into(),
        purpose: IdentityPurpose::GitSigning,
        enabled: true,
        configure_git: false,
        ssh: None,
    };
    let mut update = IdentityBindingsUpdate {
        revision: 0,
        bindings: vec![binding],
    };
    replace_identity_bindings(&db, &owner, &vm, &update)
        .await
        .unwrap();
    let (revision, original) = identity_bindings(&db, &owner, &vm).await.unwrap();
    update.revision = revision;
    replace_identity_bindings(&db, &owner, &vm, &update)
        .await
        .unwrap();
    let (revision, unchanged) = identity_bindings(&db, &owner, &vm).await.unwrap();
    assert_eq!(unchanged[0].id, original[0].id);
    assert!(
        replace_identity_bindings(&db, &other, &vm, &update)
            .await
            .is_err()
    );
    assert!(
        replace_identity_bindings(&db, &owner, &vm, &update)
            .await
            .unwrap_err()
            .is::<crate::CatalogRevisionConflict>()
    );
    update.revision = revision;
    update.bindings[0].configure_git = true;
    replace_identity_bindings(&db, &owner, &vm, &update)
        .await
        .unwrap();
    let (revision, changed) = identity_bindings(&db, &owner, &vm).await.unwrap();
    assert_ne!(changed[0].id, original[0].id);
    update.revision = revision;
    update.bindings[0].alias = "renamed".into();
    replace_identity_bindings(&db, &owner, &vm, &update)
        .await
        .unwrap();
    let (_, renamed) = identity_bindings(&db, &owner, &vm).await.unwrap();
    assert_ne!(renamed[0].id, changed[0].id);
}

#[tokio::test]
async fn host_observations_preserve_pins_and_reject_stale_generations() {
    use firemage_wire::*;
    let (db, owner, _) = fixture().await;
    let mut trust = ServerTrust {
        id: uuid::Uuid::new_v4().to_string(),
        owner_id: owner.clone(),
        alias: "forge".into(),
        description: String::new(),
        generation: 1,
        configuration: TrustConfiguration::Ssh {
            connection: None,
            host: "git.example.test".into(),
            port: 22,
            mode: SshTrustMode::Tofu,
            upstream_proxy_id: None,
        },
        public_material: vec![],
        fingerprints: vec!["SHA256:approved".into()],
        status: "ready".into(),
        status_detail: None,
        enrolled_at: Some(1),
        last_observed_at: None,
        observed_fingerprint: None,
        binding_count: 0,
    };
    publish_server_trust(&db, &owner, 0, &trust).await.unwrap();
    observe_server_trust(&db, &owner, &trust.id, 1, "SHA256:untrusted", false)
        .await
        .unwrap();
    let observed: ServerTrust =
        serde_json::from_str(&server_trust(&db, &owner, &trust.id).await.unwrap().spec).unwrap();
    assert_eq!(observed.status, "conflict");
    assert_eq!(observed.fingerprints, trust.fingerprints);
    assert_eq!(
        observed.observed_fingerprint.as_deref(),
        Some("SHA256:untrusted")
    );
    trust.generation = 2;
    publish_server_trust(&db, &owner, 1, &trust).await.unwrap();
    assert!(
        observe_server_trust(&db, &owner, &trust.id, 1, "SHA256:stale", false)
            .await
            .is_err()
    );
    let current: ServerTrust =
        serde_json::from_str(&server_trust(&db, &owner, &trust.id).await.unwrap().spec).unwrap();
    assert_eq!(current, trust);
}

#[tokio::test]
async fn deleting_user_clears_only_its_credential_history_after_dependencies_are_removed() {
    use firemage_wire::*;
    let (db, owner, other) = fixture().await;
    let identity = uuid::Uuid::new_v4().to_string();
    insert_managed_identity(
        &db,
        &owner,
        NewManagedIdentity {
            id: &identity,
            alias: "deletion-test",
            description: "",
            purpose: IdentityPurpose::SshAuth,
            metadata: &metadata(),
            ciphertext: "sealed".into(),
        },
    )
    .await
    .unwrap();
    let trust = ServerTrust {
        id: uuid::Uuid::new_v4().to_string(),
        owner_id: owner.clone(),
        alias: "deletion-test".into(),
        description: String::new(),
        generation: 1,
        configuration: TrustConfiguration::Ssh {
            connection: None,
            host: "git.example.test".into(),
            port: 22,
            mode: SshTrustMode::Tofu,
            upstream_proxy_id: None,
        },
        public_material: vec![],
        fingerprints: vec![],
        status: "pending".into(),
        status_detail: None,
        enrolled_at: None,
        last_observed_at: None,
        observed_fingerprint: None,
        binding_count: 0,
    };
    publish_server_trust(&db, &owner, 0, &trust).await.unwrap();
    for user in [&owner, &other] {
        let event: IdentityEvent = serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::new_v4().to_string(), "occurred_at": crate::now(),
            "generation": 1, "action": "import", "outcome": "allowed", "reason": "created",
            "message": "Imported credential", "destination_verified": false,
            "duration_ms": 0, "repeated": 1
        }))
        .unwrap();
        record_identity_event(&db, user, &event).await.unwrap();
    }
    let error = crate::remove_user(&db, &owner)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("managed credentials") && error.contains("server trust"),
        "{error}"
    );
    let page = |owner: String| {
        let db = db.clone();
        async move {
            identity_events_page(&db, &owner, None, None, &PageQuery::default(), None)
                .await
                .unwrap()
        }
    };
    assert_eq!(page(owner.clone()).await.total, 1);
    delete_managed_identity(&db, &owner, &identity)
        .await
        .unwrap();
    assert!(
        crate::remove_user(&db, &owner)
            .await
            .unwrap_err()
            .to_string()
            .contains("server trust")
    );
    delete_server_trust(&db, &owner, &trust.id).await.unwrap();
    crate::remove_user(&db, &owner).await.unwrap();
    assert!(crate::user(&db, &owner).await.is_err());
    assert_eq!(page(owner).await.total, 0);
    assert_eq!(page(other.clone()).await.total, 1);
    assert!(crate::user(&db, &other).await.is_ok());
}

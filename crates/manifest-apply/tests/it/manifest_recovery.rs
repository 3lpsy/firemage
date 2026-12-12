use firemage_manifest_apply::{apply, preflight};
use firemage_runtime::Runtime;
use firemage_wire::{AppliedAction, ManifestDocument, SecretSource};
use serde_json::{Value, json};

async fn fixture() -> (tempfile::TempDir, Runtime, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let other = firemage_queries::add_user(&db, "other".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(db, firemage_config::Server {
        data_dir: Some(dir.path().into()),
        asset_dir: Some(dir.path().join("assets")),
        kernel_dir: Some(dir.path().join("kernels")),
        credential_workers: Some(firemage_config::CredentialWorkerPolicy {
            uid: Some(65534), gid: Some(65534), ..Default::default()
        }),
        service_map_policy: Some(serde_json::from_value(json!({
            "enabled":true,
            "grants":[{"addresses":["127.0.0.1/32"],"ports":[{"first":23456,"last":23456}],"modes":["tcp"]}]
        })).unwrap()),
        ..Default::default()
    });
    std::fs::create_dir_all(runtime.config.kernel_dir()).unwrap();
    std::fs::write(runtime.config.kernel_dir().join("vmlinux-test"), b"kernel").unwrap();
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&owner, "bootstrap", "local-token")
        .await
        .unwrap();
    (dir, runtime, owner, other)
}

fn service_value() -> Value {
    json!({
        "version":1, "secrets":["bootstrap", "backend-ca"],
        "credential_providers":[{"name":"vault","source":{
            "kind":"vault-kv","address":"https://vault.example.invalid",
            "token_secret":"bootstrap","connection":{"route":{"mode":"direct"}}
        }}],
        "secret_sources":{"backend-ca":{
            "provider":"vault","engine":"v2","mount":"secret","path":"backend","field":"ca"
        }},
        "service_maps":[{"alias":"backend","enabled":false,
            "listener":{"mode":"tcp","bind":{"address":"127.0.0.1","port":23456}},
            "routes":[{"name":"tls","guest_port":443,"backend":{
                "mode":"tls","server_name":"backend.example.invalid",
                "trust":{"mode":"ca","certificate":{"secret":"backend-ca"}}
            }}]
        }]
    })
}

fn document(value: Value) -> ManifestDocument {
    let doc: ManifestDocument = serde_json::from_value(value).unwrap();
    doc.validate(false).unwrap();
    doc
}

#[tokio::test]
async fn service_tls_secret_bootstraps_in_one_apply_without_remote_resolution() {
    let (_dir, runtime, owner, _) = fixture().await;
    let doc = document(service_value());
    preflight(&runtime, &owner, &doc).await.unwrap();
    assert!(
        runtime
            .catalog_credential_providers(&owner)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        firemage_queries::secret(&runtime.db, &owner, "backend-ca")
            .await
            .is_err()
    );

    let first = apply(&runtime, &owner, &doc, &[], false).await.unwrap();
    assert_eq!(first.secret_sources[0].action, AppliedAction::Created);
    assert_eq!(first.service_maps[0].action, AppliedAction::Created);
    let secrets = runtime.secrets().await.unwrap().list(&owner).await.unwrap();
    let source = &secrets
        .iter()
        .find(|row| row.name == "backend-ca")
        .unwrap()
        .source;
    let SecretSource::VaultKv(source) = source else {
        panic!("missing Vault source")
    };
    assert_eq!(
        Some(&source.provider),
        first.credential_providers[0].id.as_ref()
    );
    preflight(&runtime, &owner, &doc).await.unwrap();
    let retry = apply(&runtime, &owner, &doc, &[], false).await.unwrap();
    assert_eq!(retry.secret_sources[0].action, AppliedAction::Unchanged);
    assert_eq!(retry.service_maps[0].action, AppliedAction::Unchanged);
    assert_eq!(retry.service_maps[0].id, first.service_maps[0].id);
}

#[tokio::test]
async fn service_preflight_rejects_missing_foreign_and_invalid_pending_secrets() {
    let (_dir, runtime, owner, other) = fixture().await;
    let mut value = service_value();
    value["secret_sources"] = json!({});
    let missing = document(value.clone());
    assert!(
        preflight(&runtime, &owner, &missing)
            .await
            .unwrap_err()
            .is::<firemage_queries::NotFound>()
    );
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&other, "backend-ca", "foreign-value")
        .await
        .unwrap();
    assert!(
        preflight(&runtime, &owner, &missing)
            .await
            .unwrap_err()
            .is::<firemage_queries::NotFound>()
    );

    value["secrets"] = json!(["bootstrap"]);
    let undeclared: ManifestDocument = serde_json::from_value(value).unwrap();
    assert!(undeclared.validate(false).is_err());

    let mut cyclic = service_value();
    cyclic["credential_providers"][0]["source"]["token_secret"] = json!("backend-ca");
    let cyclic: ManifestDocument = serde_json::from_value(cyclic).unwrap();
    assert!(
        preflight(&runtime, &owner, &cyclic)
            .await
            .unwrap_err()
            .to_string()
            .contains("cycle")
    );

    let mut foreign_provider = document(service_value());
    let provider = foreign_provider.credential_providers.remove(0);
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&other, "bootstrap", "other-token")
        .await
        .unwrap();
    runtime
        .create_credential_provider(&other, provider)
        .await
        .unwrap();
    assert!(
        preflight(&runtime, &owner, &foreign_provider)
            .await
            .unwrap_err()
            .to_string()
            .contains("provider name not found")
    );
    assert!(
        runtime
            .catalog_credential_providers(&owner)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(runtime.service_maps(&owner).await.unwrap().is_empty());
    assert!(
        firemage_queries::secret(&runtime.db, &owner, "backend-ca")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn trust_failure_preserves_prior_receipts_and_retry_converges() {
    let (_dir, runtime, owner, _) = fixture().await;
    let mut doc = document(json!({"version":1,"server_trust":[
        {"input":{"alias":"first-tls","configuration":{"kind":"tls","roots_mode":"system_and_provided"}},"fingerprints":[]},
        {"input":{"alias":"second-ssh","configuration":{"kind":"ssh","host":"example.invalid","port":22,"mode":"tofu"}},"fingerprints":[]}
    ]}));
    preflight(&runtime, &owner, &doc).await.unwrap();
    let error = apply(&runtime, &owner, &doc, &[], false).await.unwrap_err();
    assert!(
        error
            .source
            .to_string()
            .contains("must explicitly select Direct")
    );
    let failed = error.failed.as_ref().unwrap();
    assert_eq!(
        (&*failed.section, &*failed.key),
        ("server_trust", "second-ssh")
    );
    assert_eq!(error.applied.server_trust.len(), 1);
    let first = &error.applied.server_trust[0];
    assert_eq!(first.key, "first-tls");
    assert_eq!(first.action, AppliedAction::Created);
    let stored = runtime.server_trusts(&owner).await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(first.id.as_ref(), Some(&stored[0].id));

    let section = firemage_manifest_apply::apply_credential_trust(&runtime, &owner, &doc)
        .await
        .unwrap_err()
        .downcast::<firemage_manifest_apply::ApplyError>()
        .unwrap();
    assert_eq!(section.applied.server_trust[0].id, first.id);
    assert_eq!(
        section.applied.server_trust[0].action,
        AppliedAction::Unchanged
    );
    assert_eq!(section.failed.unwrap().key, "second-ssh");

    let firemage_wire::TrustConfiguration::Ssh { connection, .. } =
        &mut doc.server_trust[1].input.configuration
    else {
        unreachable!()
    };
    *connection = Some(firemage_wire::OutboundConnection::direct());
    preflight(&runtime, &owner, &doc).await.unwrap();
    let retry = apply(&runtime, &owner, &doc, &[], false).await.unwrap();
    assert_eq!(retry.server_trust[0].action, AppliedAction::Unchanged);
    assert_eq!(retry.server_trust[0].id, first.id);
    assert_eq!(retry.server_trust[1].action, AppliedAction::Created);
    assert_eq!(runtime.server_trusts(&owner).await.unwrap().len(), 2);
}

#[tokio::test]
async fn binding_failure_preserves_prior_grant_receipts() {
    let (_dir, runtime, owner, _) = fixture().await;
    let key = "11111111-1111-4111-8111-111111111111";
    let metadata: firemage_wire::IdentityRevision = serde_json::from_value(json!({
        "revision":1,"format_version":1,"algorithm":"ed25519","fingerprint":"SHA256:pinned",
        "unlock_mode":"managed","created_at":0,"public_material":[]
    }))
    .unwrap();
    firemage_queries::insert_managed_identity(
        &runtime.db,
        &owner,
        firemage_queries::NewManagedIdentity {
            id: key,
            alias: "signing",
            description: "",
            purpose: firemage_wire::IdentityPurpose::GitSigning,
            metadata: &metadata,
            ciphertext: "sealed-fixture".into(),
        },
    )
    .await
    .unwrap();
    let mut doc = document(json!({"version":1,
        "kernels":[{"name":"vmlinux-test","alias":"linux"}],
        "networks":[{"name":"ci","subnet":"10.77.1.0/29","gateway":"10.77.1.1","policy":{"mode":"firemage-only"}}],
        "identities":[{"alias":"signing","purpose":"git_signing","fingerprint":"SHA256:pinned"}],
        "vms":[
            {"config":{"version":1,"kernel_alias":"linux","vm":{"name":"first","kind":"job","guest_agent":true,
                "network":{"network":"ci","address":"10.77.1.2","mac":"02:00:00:00:00:02"}}}},
            {"config":{"version":1,"kernel_alias":"linux","vm":{"name":"second","kind":"job","guest_agent":false,
                "network":{"network":"ci","address":"10.77.1.3","mac":"02:00:00:00:00:03"}}}}
        ],
        "identity_bindings":[
            {"vm":"first","bindings":[{"identity_id":"signing","alias":"git","purpose":"git_signing","configure_git":true}]},
            {"vm":"second","bindings":[{"identity_id":"signing","alias":"git","purpose":"git_signing","configure_git":true}]}
        ]
    }));
    preflight(&runtime, &owner, &doc).await.unwrap();
    let error = apply(&runtime, &owner, &doc, &[], false).await.unwrap_err();
    assert!(
        error.source.to_string().contains("require the guest agent"),
        "{error}"
    );
    let failed = error.failed.as_ref().unwrap();
    assert_eq!(
        (&*failed.section, &*failed.key),
        ("identity_bindings", "second")
    );
    assert_eq!(error.applied.vms.len(), 2);
    assert_eq!(error.applied.identity_bindings.len(), 1);
    let first = &error.applied.identity_bindings[0];
    assert_eq!(first.key, "first");
    assert_eq!(first.action, AppliedAction::Updated);
    let stored = runtime
        .vm_identity_bindings(&owner, first.id.as_deref().unwrap())
        .await
        .unwrap();
    assert_eq!(stored.bindings.len(), 1);
    assert_eq!(stored.bindings[0].input.identity_id, key);

    let section = firemage_manifest_apply::apply_credential_bindings(&runtime, &owner, &doc)
        .await
        .unwrap_err()
        .downcast::<firemage_manifest_apply::ApplyError>()
        .unwrap();
    assert_eq!(section.applied.identity_bindings[0].id, first.id);
    assert_eq!(
        section.applied.identity_bindings[0].action,
        AppliedAction::Unchanged
    );
    assert_eq!(section.failed.unwrap().key, "second");

    // Retry just the binding section after removing the rejected grant, without restarting a VM.
    doc.identity_bindings[1].bindings.clear();
    let retry = firemage_manifest_apply::apply_credential_bindings(&runtime, &owner, &doc)
        .await
        .unwrap();
    assert!(
        retry
            .iter()
            .all(|row| row.action == AppliedAction::Unchanged)
    );
    assert_eq!(
        runtime
            .vm_identity_bindings(&owner, first.id.as_deref().unwrap())
            .await
            .unwrap(),
        stored
    );
}

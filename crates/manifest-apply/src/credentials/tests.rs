use super::*;
use firemage_wire::*;
use serde_json::json;

async fn fixture() -> (
    tempfile::TempDir,
    firemage_runtime::Runtime,
    String,
    String,
    String,
) {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let id = "11111111-1111-4111-8111-111111111111".to_owned();
    let metadata = IdentityRevision {
        revision: 1,
        format_version: 1,
        algorithm: "ed25519".into(),
        fingerprint: "SHA256:pinned".into(),
        public_key_digest: "SHA256:canonical".into(),
        unlock_mode: UnlockMode::Managed,
        created_at: 0,
        certificate: None,
        public_material: vec![],
    };
    firemage_queries::insert_managed_identity(
        &db,
        &owner,
        firemage_queries::NewManagedIdentity {
            id: &id,
            alias: "signing",
            description: "",
            purpose: IdentityPurpose::GitSigning,
            metadata: &metadata,
            ciphertext: "sealed".into(),
        },
    )
    .await
    .unwrap();
    let vm = firemage_queries::insert_vm(&db,&owner,"agent",json!({"name":"agent","guest_agent":true,"network":{"network":"test","address":"10.77.1.2","mac":"02:00:00:00:00:02"}}).to_string(),dir.path().join("vm.sock").display().to_string()).await.unwrap().id;
    let runtime = firemage_runtime::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            asset_dir: Some(dir.path().join("assets")),
            credential_workers: Some(firemage_config::CredentialWorkerPolicy {
                uid: Some(65534),
                gid: Some(65534),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    (dir, runtime, owner, id, vm)
}
fn document() -> ManifestDocument {
    serde_json::from_value(json!({"version":1,"identities":[{"alias":"signing","purpose":"git_signing","fingerprint":"SHA256:pinned"}],"identity_bindings":[{"vm":"agent","bindings":[{"identity_id":"signing","alias":"git","purpose":"git_signing","configure_git":true}]}]})).unwrap()
}

#[tokio::test]
async fn apply_preserves_unchanged_grants_and_explicitly_revokes_empty_sets() {
    let (_dir, runtime, owner, _, vm) = fixture().await;
    let mut doc = document();
    preflight_credentials(&runtime, &owner, &doc).await.unwrap();
    let applied = apply_credential_bindings(&runtime, &owner, &doc)
        .await
        .unwrap();
    assert_eq!(applied[0].action, AppliedAction::Updated);
    let initial = runtime.vm_identity_bindings(&owner, &vm).await.unwrap();
    let applied = apply_credential_bindings(&runtime, &owner, &doc)
        .await
        .unwrap();
    assert_eq!(applied[0].action, AppliedAction::Unchanged);
    assert_eq!(
        runtime.vm_identity_bindings(&owner, &vm).await.unwrap(),
        initial
    );
    doc.identity_bindings[0].bindings.clear();
    apply_credential_bindings(&runtime, &owner, &doc)
        .await
        .unwrap();
    assert!(
        runtime
            .vm_identity_bindings(&owner, &vm)
            .await
            .unwrap()
            .bindings
            .is_empty()
    );
}

#[tokio::test]
async fn changed_public_pins_prevent_binding_publication() {
    let (_dir, runtime, owner, id, vm) = fixture().await;
    let doc = document();
    let pins = credential_pins(&runtime, &owner, &doc).await.unwrap();
    let row = runtime.managed_identity(&owner, &id).await.unwrap();
    let mut metadata = row.active;
    metadata.revision = 2;
    metadata.fingerprint = "SHA256:rotated".into();
    firemage_queries::rotate_managed_identity(
        &runtime.db,
        &owner,
        &id,
        firemage_queries::IdentityRotation {
            generation: 1,
            metadata: &metadata,
            ciphertext: "new-sealed".into(),
            alias: "signing",
            description: "rotated",
        },
    )
    .await
    .unwrap();
    let mut binding = doc.identity_bindings[0].bindings[0].clone();
    binding.identity_id = id;
    assert!(
        runtime
            .set_vm_identity_bindings_pinned(
                &owner,
                &vm,
                IdentityBindingsUpdate {
                    revision: 0,
                    bindings: vec![binding]
                },
                &pins
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("credential changed")
    );
    assert!(
        runtime
            .vm_identity_bindings(&owner, &vm)
            .await
            .unwrap()
            .bindings
            .is_empty()
    );
    assert!(preflight_credentials(&runtime, &owner, &doc).await.is_err());
}

#[tokio::test]
async fn matching_fingerprint_does_not_substitute_a_host_ca_for_a_pinned_host_key() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (_dir, runtime, owner, _, _) = fixture().await;
    let key =
        ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519).unwrap();
    let public = key.public_key().to_openssh().unwrap();
    let mut input = TrustInput {
        alias: "forge".into(),
        description: String::new(),
        configuration: TrustConfiguration::Ssh {
            connection: Some(firemage_wire::OutboundConnection::direct()),
            host: "forge.example.test".into(),
            port: 22,
            mode: SshTrustMode::Preapproved,
            upstream_proxy_id: None,
        },
        public_material_base64: Some(
            STANDARD.encode(format!("@cert-authority forge.example.test {public}")),
        ),
    };
    let row = runtime
        .create_server_trust(&owner, input.clone())
        .await
        .unwrap();
    let mut doc = document();
    doc.server_trust = vec![ManifestServerTrust {
        input: input.clone(),
        fingerprints: row.fingerprints.clone(),
    }];
    preflight_credentials(&runtime, &owner, &doc).await.unwrap();
    input.public_material_base64 = Some(STANDARD.encode(format!("forge.example.test {public}")));
    doc.server_trust[0].input = input;
    let error = preflight_credentials(&runtime, &owner, &doc)
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("different public key or certificate authority material"),
        "{error}"
    );
    assert_eq!(
        runtime
            .server_trust(&owner, &row.id)
            .await
            .unwrap()
            .generation,
        row.generation
    );
}

/// An SSH trust input for `host:port` reached through `connection`.
fn ssh_trust(
    host: &str,
    port: u16,
    mode: SshTrustMode,
    connection: OutboundConnection,
    material: Option<String>,
) -> TrustInput {
    TrustInput {
        alias: "forge".into(),
        description: String::new(),
        configuration: TrustConfiguration::Ssh {
            connection: Some(connection),
            host: host.into(),
            port,
            mode,
            upstream_proxy_id: None,
        },
        public_material_base64: material,
    }
}

fn through_gateway() -> OutboundConnection {
    serde_json::from_value(json!({"route":{"mode":"proxy","proxy":"gateway"},"dns":"proxy"}))
        .unwrap()
}

async fn gateway(runtime: &firemage_runtime::Runtime, owner: &str) -> String {
    let input = serde_json::from_value(
        json!({"alias":"gateway","proxy":{"url":"http://127.0.0.1:9","dns":"proxy"}}),
    )
    .unwrap();
    runtime
        .create_upstream_proxy(owner, input)
        .await
        .unwrap()
        .id
}

fn material_hash(trust: &ServerTrust) -> Option<String> {
    trust
        .public_material
        .iter()
        .find(|asset| asset.role == "server-trust")
        .map(|asset| asset.sha256.clone())
}

#[tokio::test]
async fn a_trust_connection_change_updates_in_place_and_key_changes_stay_refused() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (_dir, runtime, owner, _, _) = fixture().await;
    let proxy = gateway(&runtime, &owner).await;
    let host_key = |key: &ssh_key::PrivateKey| {
        let public = key.public_key().to_openssh().unwrap();
        Some(STANDARD.encode(format!("forge.example.test {public}")))
    };
    let key =
        ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519).unwrap();
    let direct = OutboundConnection::direct();
    let preapproved = SshTrustMode::Preapproved;
    let row = runtime
        .create_server_trust(
            &owner,
            ssh_trust(
                "forge.example.test",
                22,
                preapproved,
                direct,
                host_key(&key),
            ),
        )
        .await
        .unwrap();
    let mut doc = document();
    doc.server_trust = vec![ManifestServerTrust {
        input: ssh_trust(
            "forge.example.test",
            22,
            preapproved,
            through_gateway(),
            host_key(&key),
        ),
        fingerprints: row.fingerprints.clone(),
    }];
    preflight_credentials(&runtime, &owner, &doc).await.unwrap();
    let applied = apply_credential_trust(&runtime, &owner, &doc)
        .await
        .unwrap();
    assert_eq!(applied[0].action, AppliedAction::Updated);
    let moved = runtime.server_trust(&owner, &row.id).await.unwrap();
    assert_eq!(moved.generation, row.generation + 1);
    assert_eq!(moved.fingerprints, row.fingerprints);
    assert_eq!(material_hash(&moved), material_hash(&row));
    let TrustConfiguration::Ssh { connection, .. } = &moved.configuration else {
        panic!("not an SSH trust");
    };
    assert_eq!(
        connection.as_ref().unwrap().route,
        OutboundRoute::Proxy { proxy }
    );
    let applied = apply_credential_trust(&runtime, &owner, &doc)
        .await
        .unwrap();
    assert_eq!(applied[0].action, AppliedAction::Unchanged);
    credential_pins(&runtime, &owner, &doc).await.unwrap();
    let other =
        ssh_key::PrivateKey::random(&mut rand::rngs::OsRng, ssh_key::Algorithm::Ed25519).unwrap();
    let tofu = SshTrustMode::Tofu;
    for (input, fingerprints) in [
        (
            ssh_trust(
                "other.example.test",
                22,
                preapproved,
                through_gateway(),
                host_key(&key),
            ),
            &row.fingerprints,
        ),
        (
            ssh_trust(
                "forge.example.test",
                2222,
                preapproved,
                through_gateway(),
                host_key(&key),
            ),
            &row.fingerprints,
        ),
        (
            ssh_trust(
                "forge.example.test",
                22,
                tofu,
                through_gateway(),
                host_key(&key),
            ),
            &row.fingerprints,
        ),
        (
            ssh_trust(
                "forge.example.test",
                22,
                preapproved,
                through_gateway(),
                host_key(&other),
            ),
            &vec![
                other
                    .public_key()
                    .fingerprint(Default::default())
                    .to_string(),
            ],
        ),
    ] {
        doc.server_trust[0] = ManifestServerTrust {
            input,
            fingerprints: fingerprints.clone(),
        };
        let error = preflight_credentials(&runtime, &owner, &doc)
            .await
            .unwrap_err();
        assert!(
            apply_credential_trust(&runtime, &owner, &doc)
                .await
                .is_err()
        );
        let stored = runtime.server_trust(&owner, &row.id).await.unwrap();
        assert_eq!(stored.generation, moved.generation, "{error:#}");
    }
}

#[tokio::test]
async fn an_unenrolled_tofu_trust_changes_its_connection_before_first_use() {
    let (_dir, runtime, owner, _, _) = fixture().await;
    gateway(&runtime, &owner).await;
    let tofu = |connection| {
        ssh_trust(
            "forge.example.test",
            22,
            SshTrustMode::Tofu,
            connection,
            None,
        )
    };
    let row = runtime
        .create_server_trust(&owner, tofu(OutboundConnection::direct()))
        .await
        .unwrap();
    assert!(row.fingerprints.is_empty());
    let mut doc = document();
    doc.server_trust = vec![ManifestServerTrust {
        input: tofu(through_gateway()),
        fingerprints: Vec::new(),
    }];
    preflight_credentials(&runtime, &owner, &doc).await.unwrap();
    let applied = apply_credential_trust(&runtime, &owner, &doc)
        .await
        .unwrap();
    assert_eq!(applied[0].action, AppliedAction::Updated);
    let moved = runtime.server_trust(&owner, &row.id).await.unwrap();
    assert_eq!(moved.generation, row.generation + 1);
    assert!(moved.fingerprints.is_empty());
    assert_eq!(
        (row.status.as_str(), moved.status.as_str()),
        ("pending", "pending")
    );
}

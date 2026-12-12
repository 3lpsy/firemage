use super::{fixture, upload};
use firemage_asset_git::HostTrust;
use firemage_wire::{
    AssetSourceAuth, AssetSshAuth, GitHostKeyPolicy, OutboundConnection, RemoteResourceSource,
    ResourceSourceKind,
};
use std::sync::Arc;

fn key() -> String {
    ssh_key::PrivateKey::random(&mut ssh_key::rand_core::OsRng, ssh_key::Algorithm::Ed25519)
        .unwrap()
        .public_key()
        .to_openssh()
        .unwrap()
}

#[tokio::test]
async fn tofu_is_durable_owner_scoped_and_reset_is_staged_until_publication() {
    let (_directory, runtime, owner, other) = fixture().await;
    let asset = runtime
        .assets()
        .upload_file_asset(&owner, upload("tofu"), b"old".to_vec())
        .await
        .unwrap();
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&owner, "private-key", "fixture-key")
        .await
        .unwrap();
    let source = RemoteResourceSource {
        url: "ssh://git@Git.EXAMPLE/repo".into(),
        sha256: None,
        connection: OutboundConnection::direct(),
        auth: AssetSourceAuth {
            ssh: Some(AssetSshAuth {
                username: "git".into(),
                private_key_secret: "private-key".into(),
                passphrase_secret: None,
                host_key: GitHostKeyPolicy::Tofu,
            }),
            ..Default::default()
        },
        git: Some(Default::default()),
        resolved_commit: None,
    };
    firemage_queries::replace_resource_source(
        &runtime.db,
        ResourceSourceKind::FileAsset,
        &asset.id,
        &owner,
        None,
        Some(&source),
        None,
    )
    .await
    .unwrap();
    let (client, _, _) = runtime
        .resource_client_captured(&owner, &OutboundConnection::direct(), None, None, &[])
        .await
        .unwrap();
    let mut trust = firemage_runtime_file_assets::fixture::Trust {
        host: std::sync::Arc::new(runtime.clone()),
        owner: owner.clone(),
        asset: asset.id.clone(),
        policy: GitHostKeyPolicy::Tofu,
        reset: false,
        pending: Default::default(),
        client,
    };
    let original = key();
    let replacement = key();
    trust
        .ensure_host_key("Git.EXAMPLE", 22, &original)
        .await
        .unwrap();
    assert!(
        trust
            .ensure_host_key("git.example", 22, &replacement)
            .await
            .is_err()
    );
    assert!(
        firemage_queries::asset_host_keys(&runtime.db, &other, &asset.id)
            .await
            .unwrap()
            .is_empty()
    );
    let observed = runtime
        .resource_source_view(&owner, ResourceSourceKind::FileAsset, &asset.id)
        .await
        .unwrap()
        .unwrap()
        .observed_host_key
        .unwrap();
    assert_eq!(observed.host, "git.example");
    trust.reset = true;
    trust
        .ensure_host_key("git.example", 22, &replacement)
        .await
        .unwrap();
    assert!(
        trust
            .ensure_host_key("git.example", 22, &original)
            .await
            .is_err()
    );
    assert_eq!(
        firemage_queries::asset_host_keys(&runtime.db, &owner, &asset.id)
            .await
            .unwrap()[0]
            .public_key,
        original
    );
    let pending = trust.pending.lock().unwrap().clone();
    let row = firemage_queries::file_asset(&runtime.db, &owner, &asset.id)
        .await
        .unwrap();
    let previous =
        firemage_queries::resource_source(&runtime.db, ResourceSourceKind::FileAsset, &asset.id)
            .await
            .unwrap()
            .unwrap();
    let cancelled = tokio_util::sync::CancellationToken::new();
    cancelled.cancel();
    for cancellation in [Some(&cancelled), None] {
        let catalog = runtime.assets().file_catalog().unwrap();
        let mut staged = catalog.temporary().unwrap();
        std::io::Write::write_all(&mut staged, b"new").unwrap();
        let result = runtime
            .assets()
            .swap_staged(
                &owner,
                row.clone(),
                (catalog, staged),
                firemage_runtime_file_assets::fixture::Content {
                    client: None,
                    cancellation,
                    host_keys: Some(&pending),
                    authorization: None,
                    source: Some(&source),
                    expected_source: Some(&previous),
                    filename: None,
                    size_bytes: 3,
                    sha256: &asset.sha256,
                },
            )
            .await;
        assert_eq!(result.is_err(), cancellation.is_some());
        let saved = firemage_queries::asset_host_keys(&runtime.db, &owner, &asset.id)
            .await
            .unwrap();
        assert_eq!(
            saved[0].public_key,
            if cancellation.is_some() {
                &original
            } else {
                &replacement
            }
            .as_str()
        );
    }
    trust.reset = false;
    trust
        .ensure_host_key("git.example", 22, &replacement)
        .await
        .unwrap();
    assert!(
        trust
            .ensure_host_key("git.example", 22, &original)
            .await
            .is_err()
    );
    trust.policy = GitHostKeyPolicy::KnownHosts {
        known_hosts: format!("[git.example]:2222 {original}\n"),
    };
    trust
        .ensure_host_key("git.example", 2222, &original)
        .await
        .unwrap();
    assert!(
        trust
            .ensure_host_key("git.example", 2222, &replacement)
            .await
            .is_err()
    );
    trust.policy = GitHostKeyPolicy::Ignore;
    trust
        .ensure_host_key("git.example", 22, &original)
        .await
        .unwrap();
    assert_eq!(
        firemage_queries::asset_host_keys(&runtime.db, &owner, &asset.id)
            .await
            .unwrap()[0]
            .public_key,
        replacement
    );
}

struct Revoked;
#[async_trait::async_trait]
impl firemage_outbound::ConnectionAuthorizer for Revoked {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        anyhow::bail!("fixture authorization revoked")
    }
}

#[tokio::test]
async fn revocation_after_publication_removes_staged_storage_and_journal() {
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = runtime
        .assets()
        .upload_file_asset(&owner, upload("publication"), b"old".to_vec())
        .await
        .unwrap();
    let row = firemage_queries::file_asset(&runtime.db, &owner, &asset.id)
        .await
        .unwrap();
    let (client, _, _) = runtime
        .resource_client_captured(&owner, &OutboundConnection::direct(), None, None, &[])
        .await
        .unwrap();
    let client = client.with_authorizer(Arc::new(Revoked));
    let catalog = runtime.assets().file_catalog().unwrap();
    let mut staged = catalog.temporary().unwrap();
    std::io::Write::write_all(&mut staged, b"new").unwrap();
    assert!(
        runtime
            .assets()
            .swap_staged(
                &owner,
                row,
                (catalog, staged),
                firemage_runtime_file_assets::fixture::Content {
                    client: Some(&client),
                    cancellation: None,
                    host_keys: None,
                    authorization: None,
                    source: None,
                    expected_source: None,
                    filename: None,
                    size_bytes: 3,
                    sha256: &asset.sha256,
                }
            )
            .await
            .is_err()
    );
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &asset.id)
            .await
            .unwrap(),
        b"old"
    );
    assert_eq!(
        std::fs::read_dir(runtime.config.asset_dir())
            .unwrap()
            .count(),
        1
    );
    assert_eq!(
        std::fs::read_dir(runtime.config.data_dir().join("catalog-publications"))
            .unwrap()
            .count(),
        0
    );
}

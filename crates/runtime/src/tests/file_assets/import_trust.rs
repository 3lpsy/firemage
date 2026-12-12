use super::{fixture, upload};
use firemage_asset_git::HostTrust;
use firemage_wire::{
    AssetSourceAuth, AssetSshAuth, GitHostKeyPolicy, OutboundConnection, RemoteResourceSource,
};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use std::sync::Arc;

struct RejectAuthentication;
impl russh::server::Handler for RejectAuthentication {
    type Error = russh::Error;
    async fn auth_publickey(
        &mut self,
        _: &str,
        _: &russh::keys::PublicKey,
    ) -> Result<russh::server::Auth, Self::Error> {
        Ok(russh::server::Auth::reject())
    }
}
fn private_key() -> ssh_key::PrivateKey {
    ssh_key::PrivateKey::random(&mut ssh_key::rand_core::OsRng, ssh_key::Algorithm::Ed25519)
        .unwrap()
}
fn source(url: String) -> RemoteResourceSource {
    RemoteResourceSource {
        url,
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
    }
}

#[tokio::test]
async fn failed_first_ssh_authentication_leaves_no_asset_or_host_pin() {
    let (_directory, mut runtime, owner, _) = fixture().await;
    runtime.config.outbound_private_hosts = Some(vec!["127.0.0.1".into()]);
    runtime
        .secrets()
        .await
        .unwrap()
        .put(
            &owner,
            "private-key",
            &private_key().to_openssh(Default::default()).unwrap(),
        )
        .await
        .unwrap();
    let host = private_key();
    let config = Arc::new(russh::server::Config {
        keys: vec![
            russh::keys::decode_secret_key(&host.to_openssh(Default::default()).unwrap(), None)
                .unwrap(),
        ],
        ..Default::default()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let source = source(format!(
        "ssh://git@{}/repository",
        listener.local_addr().unwrap()
    ));
    let task = tokio::spawn(async move {
        let mut sessions = tokio::task::JoinSet::new();
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let config = config.clone();
            sessions.spawn(async move {
                if let Ok(session) =
                    russh::server::run_stream(config, socket, RejectAuthentication).await
                {
                    let _ = session.await;
                }
            });
        }
    });
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        runtime.assets().import_git_asset(
            &owner,
            firemage_wire::FileAssetGitImport {
                alias: "rejected".into(),
                url: source.url,
                connection: source.connection,
                auth: source.auth,
                git: source.git.unwrap(),
            },
        ),
    )
    .await
    .unwrap();
    assert!(result.is_err());
    assert!(
        runtime
            .assets()
            .file_assets(&owner)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        firemage_orm::asset_host_keys::Entity::find()
            .filter(firemage_orm::asset_host_keys::Column::OwnerId.eq(owner))
            .all(&runtime.db)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        std::fs::read_dir(runtime.config.asset_dir())
            .unwrap()
            .count(),
        0
    );
    task.abort();
}

#[tokio::test]
async fn first_import_pins_commit_with_asset_and_source_and_rollback_on_alias_or_source_failure() {
    let (_directory, runtime, owner, _) = fixture().await;
    let existing = runtime
        .assets()
        .upload_file_asset(&owner, upload("taken"), b"cache".to_vec())
        .await
        .unwrap();
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&owner, "private-key", "fixture")
        .await
        .unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let (client, _, _) = runtime
        .resource_client_captured(&owner, &OutboundConnection::direct(), None, None, &[])
        .await
        .unwrap();
    let trust = firemage_runtime_file_assets::fixture::Trust {
        host: std::sync::Arc::new(runtime.clone()),
        owner: owner.clone(),
        asset: id.clone(),
        policy: GitHostKeyPolicy::Tofu,
        reset: true,
        pending: Default::default(),
        client,
    };
    let key = private_key().public_key().to_openssh().unwrap();
    trust
        .ensure_host_key("example.test", 22, &key)
        .await
        .unwrap();
    let pins = trust.pending.lock().unwrap().clone();
    assert_eq!(pins.len(), 1);
    assert!(
        firemage_queries::asset_host_keys(&runtime.db, &owner, &id)
            .await
            .unwrap()
            .is_empty()
    );
    let mut row = firemage_queries::file_asset(&runtime.db, &owner, &existing.id)
        .await
        .unwrap();
    row.id = id.clone();
    let source = source("ssh://git@example.test/repository".into());
    assert!(
        firemage_queries::insert_file_asset_with_source_and_trust(
            &runtime.db,
            row.clone(),
            Some(&source),
            None,
            &pins
        )
        .await
        .is_err()
    );
    row.alias = "available".into();
    let mut invalid = source.clone();
    invalid.auth.ssh.as_mut().unwrap().private_key_secret = "absent".into();
    assert!(
        firemage_queries::insert_file_asset_with_source_and_trust(
            &runtime.db,
            row.clone(),
            Some(&invalid),
            None,
            &pins
        )
        .await
        .is_err()
    );
    assert!(
        firemage_queries::file_asset(&runtime.db, &owner, &id)
            .await
            .is_err()
    );
    assert!(
        firemage_queries::asset_host_keys(&runtime.db, &owner, &id)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        firemage_queries::resource_source(
            &runtime.db,
            firemage_wire::ResourceSourceKind::FileAsset,
            &id
        )
        .await
        .unwrap()
        .is_none()
    );
    firemage_queries::insert_file_asset_with_source_and_trust(
        &runtime.db,
        row,
        Some(&source),
        None,
        &pins,
    )
    .await
    .unwrap();
    assert_eq!(
        firemage_queries::asset_host_keys(&runtime.db, &owner, &id)
            .await
            .unwrap(),
        pins
    );
    assert!(
        firemage_queries::resource_source(
            &runtime.db,
            firemage_wire::ResourceSourceKind::FileAsset,
            &id
        )
        .await
        .unwrap()
        .is_some()
    );
}

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

struct Remote(AtomicUsize);

#[async_trait::async_trait]
impl firemage_secrets::VaultTransport for Remote {
    async fn read(
        &self,
        request: firemage_secrets::VaultRequest,
    ) -> anyhow::Result<serde_json::Value> {
        assert_eq!(request.token.expose(), "bootstrap-token");
        let generation = self.0.load(Ordering::SeqCst);
        anyhow::ensure!(generation < 2, "fixture Vault denied refresh");
        Ok(serde_json::json!({"data":{"password":format!("password-{generation}")}}))
    }
}

#[tokio::test]
async fn registry_captures_vault_credentials_and_rejects_refreshed_or_expired_snapshots() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "registry-owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let other = firemage_queries::add_user(&db, "other-owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let remote = Arc::new(Remote(AtomicUsize::new(0)));
    let vault = firemage_secrets::Vault::new(db.clone(), directory.path())
        .await
        .unwrap()
        .with_transport(remote.clone());
    vault
        .put(&owner, "bootstrap", "bootstrap-token")
        .await
        .unwrap();
    let provider = firemage_queries::insert_credential_provider(
        &db,
        &owner,
        &serde_json::from_value(serde_json::json!({"name":"vault", "source":{
            "kind":"vault-kv", "address":"https://vault.example.test",
            "token_secret":"bootstrap", "cache_ttl_seconds":1,
            "connection":{"route":{"mode":"direct"}}
        }}))
        .unwrap(),
    )
    .await
    .unwrap();
    vault
        .put_source(
            &owner,
            "registry-password",
            &firemage_wire::SecretSourceUpdate {
                revision: None,
                source: firemage_wire::VaultKvSource {
                    provider: provider.id,
                    engine: firemage_wire::VaultKvEngine::V1,
                    mount: "secret".into(),
                    path: "registry".into(),
                    field: "password".into(),
                    version: None,
                },
            },
        )
        .await
        .unwrap();
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    assert!(runtime.secrets.set(vault.clone()).is_ok());
    let access = serde_json::from_value(serde_json::json!({"auth":{
        "kind":"basic", "username":"robot", "password_secret":"registry-password"
    }}))
    .unwrap();
    let route = firemage_wire::OutboundConnection::direct();
    let first = runtime
        .registry_options(&owner, Some(&access), Some(&route))
        .await
        .unwrap();
    assert!(matches!(&first.credentials,
        firemage_assets::RegistryCredentials::Basic { username, password }
            if username == "robot" && password == "password-0"));
    first.ensure_authorized().await.unwrap();
    assert!(
        runtime
            .registry_options(&other, Some(&access), Some(&route))
            .await
            .is_err()
    );

    remote.0.store(1, Ordering::SeqCst);
    vault.refresh(&owner, "registry-password").await.unwrap();
    assert!(first.ensure_authorized().await.is_err());
    let second = runtime
        .registry_options(&owner, Some(&access), Some(&route))
        .await
        .unwrap();
    assert!(matches!(&second.credentials,
        firemage_assets::RegistryCredentials::Basic { password, .. } if password == "password-1"));
    second.ensure_authorized().await.unwrap();
    let batch = vault
        .resolve_batch(&owner, &["registry-password".into()])
        .await
        .unwrap();
    let deadline = batch.stamp.expires_at.unwrap();
    remote.0.store(2, Ordering::SeqCst);
    tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
    assert!(second.ensure_authorized().await.is_err());
    assert!(
        runtime
            .registry_options(&owner, Some(&access), Some(&route))
            .await
            .is_err()
    );
}

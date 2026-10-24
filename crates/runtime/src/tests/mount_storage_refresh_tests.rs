use firemage_mount_storage::{RequestAuthorizer, S3Storage, StorageGrant};
use firemage_secrets::{Vault, VaultRequest, VaultTransport};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::sync::Mutex;

struct RemoteVault {
    document: Mutex<Option<serde_json::Value>>,
    reads: AtomicUsize,
}

#[async_trait::async_trait]
impl VaultTransport for RemoteVault {
    async fn read(&self, request: VaultRequest) -> anyhow::Result<serde_json::Value> {
        assert_eq!(request.token.expose(), "bootstrap-token");
        assert_eq!(
            request.url.as_str(),
            "https://vault.example.test/v1/secret/aws"
        );
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.document
            .lock()
            .await
            .clone()
            .ok_or_else(|| anyhow::anyhow!("fixture Vault access denied"))
    }
}

struct Route {
    runtime: crate::Runtime,
    owner: String,
}

#[async_trait::async_trait]
impl RequestAuthorizer for Route {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        self.runtime.ensure_resource_owner(&self.owner).await
    }

    async fn routed_client(&self) -> anyhow::Result<Option<firemage_outbound::RoutedClient>> {
        self.runtime
            .resource_client(
                &self.owner,
                &firemage_wire::OutboundConnection::direct(),
                None,
                &[],
            )
            .await
            .map(Some)
    }
}

#[tokio::test]
async fn retained_s3_refreshes_vault_bundle_and_rejects_failed_refresh_before_request() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "storage-owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let remote = Arc::new(RemoteVault {
        document: Mutex::new(Some(serde_json::json!({"data": {
            "access": "AKIA-FIRST", "secret": "first-signing-key", "token": "first-token"
        }}))),
        reads: AtomicUsize::new(0),
    });
    let vault = Vault::new(db.clone(), directory.path())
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
            "token_secret":"bootstrap", "cache_ttl_seconds":60,
            "connection":{"route":{"mode":"direct"}}
        }}))
        .unwrap(),
    )
    .await
    .unwrap();
    for field in ["access", "secret", "token"] {
        vault
            .put_source(
                &owner,
                field,
                &firemage_wire::SecretSourceUpdate {
                    revision: None,
                    source: firemage_wire::VaultKvSource {
                        provider: provider.id.clone(),
                        engine: firemage_wire::VaultKvEngine::V1,
                        mount: "secret".into(),
                        path: "aws".into(),
                        field: field.into(),
                        version: None,
                    },
                },
            )
            .await
            .unwrap();
    }
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            outbound_private_hosts: Some(vec!["127.0.0.1".into()]),
            ..Default::default()
        },
    );
    assert!(runtime.secrets.set(vault.clone()).is_ok());
    let requests = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let observed = requests.clone();
    let app =
        axum::Router::new().fallback(axum::routing::get(move |headers: axum::http::HeaderMap| {
            let observed = observed.clone();
            async move {
                observed.lock().await.push((
                    headers["authorization"].to_str().unwrap().to_owned(),
                    headers["x-amz-security-token"].to_str().unwrap().to_owned(),
                ));
                "<ListBucketResult><IsTruncated>false</IsTruncated></ListBucketResult>"
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let storage = S3Storage::new_routed(
        StorageGrant {
            mount_id: uuid::Uuid::new_v4().to_string(),
            epoch: 1,
            backend: firemage_mount_types::S3Backend::Garage,
            endpoint,
            region: "garage".into(),
            bucket: "files".into(),
            prefix: "shared".into(),
            provider: firemage_credentials::ProviderSource::StoredAws {
                access_key_secret: "access".into(),
                secret_key_secret: "secret".into(),
                session_token_secret: Some("token".into()),
            },
            limits: Default::default(),
            include: firemage_mount_types::default_include_patterns(),
            ignore: Vec::new(),
            allow_http: true,
            allow_private: true,
            allow_uncoordinated_writes: false,
        },
        Arc::new(runtime.credentials_resolver(&owner).unwrap()),
        Arc::new(vault.scoped(owner.clone())),
        Arc::new(Route {
            runtime,
            owner: owner.clone(),
        }),
    )
    .unwrap();
    assert!(storage.scan().await.unwrap().is_empty());
    assert_eq!(remote.reads.load(Ordering::SeqCst), 1);
    *remote.document.lock().await = Some(serde_json::json!({"data": {
        "access": "AKIA-SECOND", "secret": "second-signing-key", "token": "second-token"
    }}));
    assert!(storage.scan().await.unwrap().is_empty());
    assert_eq!(remote.reads.load(Ordering::SeqCst), 1);
    vault.refresh(&owner, "access").await.unwrap();
    assert!(storage.scan().await.unwrap().is_empty());
    assert_eq!(remote.reads.load(Ordering::SeqCst), 2);
    let observed = requests.lock().await;
    assert_eq!(observed.len(), 3);
    for (request, token) in &observed[..2] {
        assert!(request.contains("Credential=AKIA-FIRST/"));
        assert_eq!(token, "first-token");
    }
    assert!(observed[2].0.contains("Credential=AKIA-SECOND/"));
    assert_eq!(observed[2].1, "second-token");
    drop(observed);
    *remote.document.lock().await = None;
    vault.refresh(&owner, "access").await.unwrap();
    assert!(storage.scan().await.is_err());
    assert_eq!(remote.reads.load(Ordering::SeqCst), 3);
    assert_eq!(requests.lock().await.len(), 3);
    server.abort();
}

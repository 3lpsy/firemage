use firemage_mount_storage::{RequestAuthorizer, S3Endpoint, S3Storage, StorageGrant};
use firemage_mount_sync::Endpoint;
use std::{sync::Arc, time::Duration};

struct Authorization(sea_orm::DatabaseConnection);

#[async_trait::async_trait]
impl RequestAuthorizer for Authorization {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        firemage_queries::users(&self.0).await?;
        // End the request immediately after SQLx queues the connection return.
        anyhow::bail!("fixture authorization denied")
    }
}

struct Secrets;

#[async_trait::async_trait]
impl firemage_request_signing::SecretResolver for Secrets {
    async fn resolve(&self, _: &str) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        anyhow::bail!("fixture has no credentials")
    }
}

#[tokio::test]
async fn idle_storage_endpoint_returns_database_connection() {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let grant = StorageGrant {
        include: firemage_mount_types::default_include_patterns(),
        mount_id: uuid::Uuid::new_v4().to_string(),
        epoch: 1,
        backend: firemage_mount_types::S3Backend::Garage,
        endpoint: "http://127.0.0.1:1".into(),
        region: "garage".into(),
        bucket: "files".into(),
        prefix: "shared".into(),
        provider: firemage_credentials::ProviderSource::StoredAws {
            access_key_secret: "key".into(),
            secret_key_secret: "secret".into(),
            session_token_secret: None,
        },
        limits: Default::default(),
        ignore: Vec::new(),
        allow_http: true,
        allow_private: true,
        allow_uncoordinated_writes: false,
    };
    let storage = S3Storage::new(
        grant,
        Default::default(),
        Arc::new(firemage_credentials::Resolver::new(Default::default()).unwrap()),
        Arc::new(Secrets),
    )
    .await
    .unwrap()
    .with_authorizer(Arc::new(Authorization(db.clone())));
    let (idle, admitted) = tokio::sync::oneshot::channel();
    let (stop, stopped) = std::sync::mpsc::channel();
    let broker = std::thread::spawn(move || {
        let mut endpoint = S3Endpoint::new(storage).unwrap();
        assert_eq!(
            endpoint.scan().unwrap_err().to_string(),
            "fixture authorization denied"
        );
        idle.send(()).unwrap();
        stopped.recv().unwrap();
        drop(endpoint);
    });
    admitted.await.unwrap();
    let query = tokio::time::timeout(Duration::from_secs(2), firemage_queries::users(&db)).await;
    stop.send(()).unwrap();
    broker.join().unwrap();
    assert!(
        query.is_ok(),
        "idle storage broker retained the database connection"
    );
    assert!(query.unwrap().unwrap().is_empty());
}

mod refresh;

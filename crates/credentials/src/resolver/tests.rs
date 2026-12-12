use super::*;
use tokio::{io::AsyncWriteExt, net::TcpListener};
struct NoSecrets;
#[async_trait::async_trait]
impl SecretResolver for NoSecrets {
    async fn resolve(&self, _: &str) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        anyhow::bail!("unavailable")
    }
}
#[tokio::test]
async fn expired_bundle_refresh_failure_does_not_fall_back() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        assert!(
            crate::test_http::request(&mut stream)
                .await
                .starts_with("PUT ")
        );
        stream.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
    });
    let resolver = Resolver::new(BTreeMap::from([(
        "allowed".into(),
        MetadataProfile {
            connection: serde_json::from_str(r#"{"route":{"mode":"direct"}}"#).unwrap(),
            endpoint: format!("http://{address}"),
            allow_loopback: true,
        },
    )]))
    .unwrap();
    *resolver.cache.get("allowed").unwrap().lock().await = Cached {
        credentials: Some(AwsCredentials {
            access_key: "old-access".into(),
            secret_key: "old-secret".into(),
            session_token: Some("old-token".into()),
            expires_at: Some(std::time::SystemTime::now() - Duration::from_secs(1)),
        }),
        failed_at: None,
        stamp: None,
    };
    let source = ProviderSource::Ec2ImdsV2 {
        profile: "allowed".into(),
    };
    assert!(resolver.resolve(&source, &NoSecrets).await.is_err());
    task.await.unwrap();
    assert!(
        resolver
            .resolve(&source, &NoSecrets)
            .await
            .unwrap_err()
            .to_string()
            .contains("backing off")
    );
    assert!(
        resolver
            .resolve(
                &ProviderSource::Ec2ImdsV2 {
                    profile: "ungranted".into()
                },
                &NoSecrets
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn stalled_metadata_profile_does_not_block_cached_profile() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (entered, waiting) = tokio::sync::oneshot::channel();
    let (release, resumed) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        crate::test_http::request(&mut stream).await;
        entered.send(()).unwrap();
        resumed.await.unwrap();
        stream.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
    });
    let profiles = ["stalled", "cached"]
        .into_iter()
        .map(|name| {
            (
                name.into(),
                MetadataProfile {
                    connection: serde_json::from_str(r#"{"route":{"mode":"direct"}}"#).unwrap(),
                    endpoint: format!("http://{address}"),
                    allow_loopback: true,
                },
            )
        })
        .collect();
    let resolver = std::sync::Arc::new(Resolver::new(profiles).unwrap());
    resolver
        .cache
        .get("cached")
        .unwrap()
        .lock()
        .await
        .credentials = Some(AwsCredentials {
        access_key: "cached-access".into(),
        secret_key: "cached-secret".into(),
        session_token: None,
        expires_at: Some(std::time::SystemTime::now() + Duration::from_secs(3600)),
    });
    let fetcher = resolver.clone();
    let pending = tokio::spawn(async move {
        fetcher
            .resolve(
                &ProviderSource::Ec2ImdsV2 {
                    profile: "stalled".into(),
                },
                &NoSecrets,
            )
            .await
    });
    waiting.await.unwrap();
    let cached = tokio::time::timeout(
        Duration::from_secs(1),
        resolver.resolve(
            &ProviderSource::Ec2ImdsV2 {
                profile: "cached".into(),
            },
            &NoSecrets,
        ),
    )
    .await;
    release.send(()).unwrap();
    server.await.unwrap();
    assert!(pending.await.unwrap().is_err());
    assert_eq!(cached.unwrap().unwrap().access_key, "cached-access");
}

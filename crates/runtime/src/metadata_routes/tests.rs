use crate::Runtime;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

async fn headers(stream: &mut tokio::net::TcpStream) -> String {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        assert!(bytes.len() < 16384);
        bytes.push(stream.read_u8().await.unwrap());
    }
    String::from_utf8(bytes).unwrap()
}

#[tokio::test]
async fn host_metadata_profile_routes_v2_through_owned_proxy_and_revokes_cached_bundle() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let task = tokio::spawn(async move {
        for index in 0..6 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let connect = headers(&mut stream).await;
            assert!(connect.starts_with("CONNECT 169.254.169.254:80 HTTP/1.1\r\n"));
            assert!(!connect.contains("metadata-token"));
            stream
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .await
                .unwrap();
            let request = headers(&mut stream).await;
            count.fetch_add(1, Ordering::SeqCst);
            let body = match index % 3 {
                0 => {
                    assert!(request.starts_with("PUT /latest/api/token "));
                    "metadata-token"
                }
                1 => {
                    assert!(request.contains("x-aws-ec2-metadata-token: metadata-token"));
                    "role"
                }
                _ => {
                    assert!(
                        request.starts_with("GET /latest/meta-data/iam/security-credentials/role ")
                    );
                    r#"{"Code":"Success","AccessKeyId":"AKIAMETADATA","SecretAccessKey":"private-key","Token":"session","Expiration":"2099-01-01T00:00:00Z"}"#
                }
            };
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        }
    });
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "metadata-owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let foreign = firemage_queries::add_user(&db, "metadata-other".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let proxy_input = serde_json::from_value(serde_json::json!({"alias":"metadata", "proxy":{"url":format!("http://{address}"),"dns":"server"}})).unwrap();
    let proxy = firemage_queries::insert_upstream_proxy(&db, &owner, &proxy_input)
        .await
        .unwrap();
    let mut policy = firemage_config::MountHostPolicy::default();
    policy.metadata_profiles.insert(
        "instance".into(),
        firemage_config::MountMetadataGrant {
            owners: vec![owner.clone()],
            profile: firemage_credentials::MetadataProfile {
                connection: firemage_wire::OutboundConnection {
                    route: firemage_wire::OutboundRoute::Proxy {
                        proxy: proxy.id.clone(),
                    },
                    dns: None,
                },
                ..Default::default()
            },
        },
    );
    let runtime = Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(directory.path().to_owned()),
            mount_policy: Some(policy),
            ..Default::default()
        },
    );
    let input = firemage_wire::CredentialProviderInput {
        name: "instance".into(),
        source: firemage_wire::ProviderSource::Ec2ImdsV2 {
            profile: "instance".into(),
        },
    };
    assert!(
        runtime
            .create_credential_provider(&foreign, input.clone())
            .await
            .is_err()
    );
    let provider = runtime
        .create_credential_provider(&owner, input)
        .await
        .unwrap();
    let resolver = runtime.egress_secrets(&owner).await.unwrap();
    let bundle = resolver.resolve_aws(&provider.id).await.unwrap();
    assert_eq!(bundle.access_key.expose(), "AKIAMETADATA");
    assert_eq!(requests.load(Ordering::SeqCst), 3);
    resolver.resolve_aws(&provider.id).await.unwrap();
    assert_eq!(requests.load(Ordering::SeqCst), 3);
    assert!(
        runtime
            .delete_upstream_proxy(&owner, &proxy.id)
            .await
            .is_err()
    );
    let update = firemage_wire::UpstreamProxyUpdate {
        revision: 1,
        input: proxy_input,
    };
    firemage_queries::update_upstream_proxy(&db, &owner, &proxy.id, &update)
        .await
        .unwrap();
    assert!(resolver.ensure_current(&bundle.stamp).await.is_err());
    resolver.resolve_aws(&provider.id).await.unwrap();
    assert_eq!(requests.load(Ordering::SeqCst), 6);
    task.await.unwrap();
}

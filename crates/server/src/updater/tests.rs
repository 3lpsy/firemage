use super::transfer;
use firemage_outbound::{
    ClientPolicy, ConnectionAuthorizer, NoSecrets, PublicResolver, RoutedClient,
};
use std::{sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Permit;
#[async_trait::async_trait]
impl ConnectionAuthorizer for Permit {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn update_fetch_enforces_bounds_redirect_grants_and_optional_notes() {
    let (ca, tls) = crate::oidc_tls_tests::certificate(901);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let tls = tls.clone();
            tokio::spawn(async move {
                let mut stream = tls.accept(stream).await.unwrap();
                let mut headers = Vec::new();
                while !headers.ends_with(b"\r\n\r\n") {
                    headers.push(stream.read_u8().await.unwrap());
                    assert!(headers.len() < 8192);
                }
                let request = String::from_utf8(headers).unwrap();
                let response = if request.starts_with("GET /private ") {
                    "HTTP/1.1 302 Found\r\nLocation: https://127.0.0.2/private\r\nContent-Length: 0\r\n\r\n"
                } else if request.starts_with("GET /http ") {
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1/plain\r\nContent-Length: 0\r\n\r\n"
                } else if request.starts_with("GET /CHANGELOG.md ") {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n"
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc"
                };
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    let client = RoutedClient::new(
        ClientPolicy {
            timeout: Duration::from_secs(10),
            ..Default::default()
        },
        firemage_config::DestinationDns::Server,
        PublicResolver::new(&["127.0.0.1".into()]),
        Default::default(),
        Arc::new(NoSecrets),
        Arc::new(Permit),
        Some(ca),
    )
    .unwrap();
    let url = format!("https://{address}");
    assert_eq!(
        transfer::bytes(&client, &format!("{url}/small"), 3)
            .await
            .unwrap(),
        b"abc"
    );
    assert!(
        transfer::bytes(&client, &format!("{url}/small"), 2)
            .await
            .is_err()
    );
    assert!(
        transfer::bytes(&client, &format!("{url}/private"), 100)
            .await
            .unwrap_err()
            .to_string()
            .contains("public destination")
    );
    assert!(
        transfer::bytes(&client, &format!("{url}/http"), 100)
            .await
            .unwrap_err()
            .to_string()
            .contains("HTTPS")
    );
    let config = firemage_config::Updater {
        artifact_url_template: format!("{url}/{{artifact}}"),
        ..Default::default()
    };
    let manifest = firemage_update::Manifest {
        schema_version: 1,
        version: "1.0.0".into(),
        artifacts: vec![],
        notes: Some(firemage_update::Notes {
            name: "CHANGELOG.md".into(),
            size: 3,
            sha256: firemage_update::digest(b"abc"),
        }),
    };
    assert!(transfer::notes(&client, &config, &manifest).await.is_none());
    let staged = tempfile::NamedTempFile::new().unwrap();
    let artifact = firemage_update::Artifact {
        component: "firemage".into(),
        platform: "linux-x86_64".into(),
        name: "firemage-linux-v1.0.0-x86_64".into(),
        size: 3,
        sha256: firemage_update::digest(b"def"),
    };
    assert!(
        transfer::artifact(&client, &format!("{url}/small"), &artifact, &staged)
            .await
            .unwrap_err()
            .to_string()
            .contains("SHA-256")
    );
    server.abort();
}

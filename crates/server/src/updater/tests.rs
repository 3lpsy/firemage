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
    let (ca, tls) = crate::tests::oidc_tls::certificate(901);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let tls = tls.clone();
            tokio::spawn(async move {
                let Ok(mut stream) = tls.accept(stream).await else {
                    return;
                };
                let mut headers = Vec::new();
                while !headers.ends_with(b"\r\n\r\n") {
                    let Ok(byte) = stream.read_u8().await else {
                        return;
                    };
                    headers.push(byte);
                    assert!(headers.len() < 8192);
                }
                let Ok(request) = String::from_utf8(headers) else {
                    return;
                };
                // Each task answers once; announce close so reqwest never reuses a closing socket.
                let response = if request.starts_with("GET /private ") {
                    "HTTP/1.1 302 Found\r\nLocation: https://127.0.0.2/private\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                } else if request.starts_with("GET /http ") {
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1/plain\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                } else if request.starts_with("GET /CHANGELOG.md ") {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc"
                };
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.flush().await;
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
            .unwrap_err()
            .to_string()
            .contains("too large")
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

// A running check holds only its own guard: status answers at once and a second check is
// refused instead of queueing behind the first.
#[tokio::test]
async fn status_answers_while_a_check_is_running() {
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let admin = firemage_queries::add_user(&db, "admin".into(), None, true, None)
        .await
        .unwrap();
    let token = firemage_auth::new_token("session");
    let expires_at = firemage_queries::now() + 600;
    let hash = firemage_auth::token_hash(&token);
    firemage_queries::insert_credential(&db, &admin.id, hash, "session", "test", expires_at)
        .await
        .unwrap();
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        ..Default::default()
    };
    let app = crate::App::new(firemage_runtime::Runtime::new(db, config)).unwrap();
    let running = app.update_checks.running.lock().await;
    let router = crate::router(app.clone());
    let send = |method: &str, path: &str| {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap();
        router.clone().oneshot(request)
    };
    let status = tokio::time::timeout(
        Duration::from_secs(5),
        send("GET", "/v1/host/updates/status"),
    )
    .await
    .expect("status waited for the running check")
    .unwrap();
    assert_eq!(status.status(), StatusCode::OK);
    let check = send("POST", "/v1/host/updates/check").await.unwrap();
    assert_eq!(check.status(), StatusCode::CONFLICT);
    let body = to_bytes(check.into_body(), 4096).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("already running"));
    drop(running);
}

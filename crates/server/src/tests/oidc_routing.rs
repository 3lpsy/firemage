use crate::App;
use std::sync::{Arc, Mutex};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

pub(crate) struct ProxyFixture {
    pub address: std::net::SocketAddr,
    pub paths: Arc<Mutex<Vec<String>>>,
    pub task: tokio::task::JoinHandle<()>,
}

// Records actual HTTP requests after CONNECT, then relays each connection to the fixed issuer.
pub(crate) async fn proxy(destination: std::net::SocketAddr) -> ProxyFixture {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let paths = Arc::new(Mutex::new(Vec::new()));
    let recorded = paths.clone();
    let task = tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let paths = recorded.clone();
            tokio::spawn(async move {
                let mut headers = Vec::new();
                while !headers.ends_with(b"\r\n\r\n") {
                    headers.push(stream.read_u8().await.unwrap());
                }
                assert!(
                    String::from_utf8_lossy(&headers)
                        .starts_with(&format!("CONNECT {destination} HTTP/1.1\r\n"))
                );
                let mut upstream = tokio::net::TcpStream::connect(destination).await.unwrap();
                stream
                    .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    .await
                    .unwrap();
                headers.clear();
                while !headers.ends_with(b"\r\n\r\n") {
                    headers.push(stream.read_u8().await.unwrap());
                }
                let request = String::from_utf8_lossy(&headers);
                paths
                    .lock()
                    .unwrap()
                    .push(request.lines().next().unwrap().to_owned());
                assert!(
                    !request
                        .to_ascii_lowercase()
                        .contains("proxy-authorization:")
                );
                upstream.write_all(&headers).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
            });
        }
    });
    ProxyFixture {
        address,
        paths,
        task,
    }
}

pub(crate) async fn select_proxy(app: &mut App, address: std::net::SocketAddr) -> (String, String) {
    let owner =
        firemage_queries::add_user(&app.runtime.db, "proxy-owner".into(), None, false, None)
            .await
            .unwrap();
    let input = serde_json::from_value(serde_json::json!({
        "alias":"oidc", "proxy":{"url":format!("http://{address}"), "dns":"server"}
    }))
    .unwrap();
    let proxy = firemage_queries::insert_upstream_proxy(&app.runtime.db, &owner.id, &input)
        .await
        .unwrap();
    app.runtime.config.oidc_outbound = Some(firemage_config::OidcOutbound {
        owner: Some(owner.id.clone()),
        connection: firemage_config::OutboundConnection {
            route: firemage_config::OutboundRoute::Proxy {
                proxy: proxy.id.clone(),
            },
            dns: None,
        },
    });
    app.runtime.config.outbound_private_hosts = Some(vec!["127.0.0.1".into()]);
    (owner.id, proxy.id)
}

#[tokio::test]
async fn proxy_failure_revocation_and_wrong_owner_never_fall_back_to_direct() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let destination = listener.local_addr().unwrap();
    let issuer = format!("http://{destination}");
    let document = serde_json::json!({"issuer":issuer});
    let provider = tokio::spawn(async move {
        axum::serve(
            listener,
            axum::Router::new().route(
                "/.well-known/openid-configuration",
                axum::routing::get(move || async { axum::Json(document) }),
            ),
        )
        .await
        .unwrap();
    });
    let proxy = proxy(destination).await;
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let mut app = App::new(firemage_runtime::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            oidc_issuer: Some(issuer),
            oidc_client_id: Some("test".into()),
            ..Default::default()
        },
    ))
    .unwrap();
    let (owner, _) = select_proxy(&mut app, proxy.address).await;
    let (client, _) = crate::oidc::discovery(&app).await.unwrap();
    assert_eq!(proxy.paths.lock().unwrap().len(), 1);
    let mut account = firemage_queries::user(&app.runtime.db, &owner)
        .await
        .unwrap();
    account.disabled = true;
    firemage_queries::update_user(&app.runtime.db, account.clone())
        .await
        .unwrap();
    assert!(client.ensure_authorized().await.is_err());
    assert!(crate::oidc::discovery(&app).await.is_err());
    assert_eq!(proxy.paths.lock().unwrap().len(), 1);
    account.disabled = false;
    firemage_queries::update_user(&app.runtime.db, account)
        .await
        .unwrap();
    let other = firemage_queries::add_user(&app.runtime.db, "other".into(), None, false, None)
        .await
        .unwrap();
    app.runtime.config.oidc_outbound.as_mut().unwrap().owner = Some(other.id);
    assert!(crate::oidc::discovery(&app).await.is_err());
    app.runtime.config.oidc_outbound.as_mut().unwrap().owner = Some(owner);
    proxy.task.abort();
    let _ = proxy.task.await;
    assert!(crate::oidc::discovery(&app).await.is_err());
    assert_eq!(proxy.paths.lock().unwrap().len(), 1);
    provider.abort();
}

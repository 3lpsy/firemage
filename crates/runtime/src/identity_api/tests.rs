use firemage_wire::{
    OutboundConnection, OutboundRoute, SshTrustMode, TrustConfiguration, TrustInput,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

mod check_fixture;

struct SshServer(Arc<AtomicUsize>);
impl russh::server::Handler for SshServer {
    type Error = russh::Error;
    async fn auth_none(&mut self, _: &str) -> Result<russh::server::Auth, Self::Error> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(russh::server::Auth::reject())
    }
}

#[tokio::test]
async fn ssh_enrollment_uses_explicit_proxy_and_records_its_route() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "ssh-owner".into(), None, true, None)
        .await
        .unwrap();
    let runtime = crate::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            asset_dir: Some(directory.path().join("assets")),
            outbound_private_hosts: Some(vec!["127.0.0.1".into()]),
            ..Default::default()
        },
    );
    let key =
        ssh_key::PrivateKey::random(&mut ssh_key::rand_core::OsRng, ssh_key::Algorithm::Ed25519)
            .unwrap();
    let expected = key.public_key().fingerprint(Default::default()).to_string();
    let key =
        russh::keys::decode_secret_key(&key.to_openssh(Default::default()).unwrap(), None).unwrap();
    let server_config = Arc::new(russh::server::Config {
        keys: vec![key],
        ..Default::default()
    });
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let destination = origin.local_addr().unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let authentications = Arc::new(AtomicUsize::new(0));
    let accepted = connections.clone();
    let auth = authentications.clone();
    let server = tokio::spawn(async move {
        let mut tasks = tokio::task::JoinSet::new();
        loop {
            let (socket, _) = origin.accept().await.unwrap();
            accepted.fetch_add(1, Ordering::SeqCst);
            let config = server_config.clone();
            let handler = SshServer(auth.clone());
            tasks.spawn(async move {
                if let Ok(session) = russh::server::run_stream(config, socket, handler).await {
                    let _ = session.await;
                }
            });
        }
    });
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_address = proxy.local_addr().unwrap();
    let denied = Arc::new(AtomicBool::new(false));
    let refusal = denied.clone();
    let proxy_task = tokio::spawn(async move {
        let mut tasks = tokio::task::JoinSet::new();
        loop {
            let (mut socket, _) = proxy.accept().await.unwrap();
            let refusal = refusal.clone();
            tasks.spawn(async move {
                let mut header = Vec::new();
                while !header.ends_with(b"\r\n\r\n") {
                    header.push(socket.read_u8().await.unwrap());
                    assert!(header.len() < 65536);
                }
                assert!(
                    String::from_utf8(header)
                        .unwrap()
                        .starts_with(&format!("CONNECT {destination} HTTP/1.1\r\n"))
                );
                if refusal.load(Ordering::SeqCst) {
                    socket
                        .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                        .await
                        .unwrap();
                } else {
                    let mut origin = TcpStream::connect(destination).await.unwrap();
                    socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut socket, &mut origin).await;
                }
            });
        }
    });
    let proxy = runtime.create_upstream_proxy(&owner.id, serde_json::from_value(serde_json::json!({
        "alias": "ssh-proxy", "proxy": {"url": format!("http://{proxy_address}"), "dns": "server"}
    })).unwrap()).await.unwrap();
    let configuration = TrustConfiguration::Ssh {
        host: destination.ip().to_string(),
        port: destination.port(),
        mode: SshTrustMode::Tofu,
        upstream_proxy_id: None,
        connection: Some(OutboundConnection {
            route: OutboundRoute::Proxy {
                proxy: proxy.id.clone(),
            },
            dns: None,
        }),
    };
    let trust = runtime
        .create_server_trust(
            &owner.id,
            TrustInput {
                alias: "routed-ssh".into(),
                description: String::new(),
                configuration: configuration.clone(),
                public_material_base64: None,
            },
        )
        .await
        .unwrap();
    let enrolled = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        runtime
            .credentials()
            .enroll_test_ssh_trust(&owner.id, &trust.id),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(enrolled.fingerprints, [expected]);
    assert_eq!(connections.load(Ordering::SeqCst), 1);
    assert_eq!(
        authentications.load(Ordering::SeqCst),
        0,
        "enrollment must not offer credentials"
    );
    let events = runtime
        .managed_identity_events(&owner.id, &Default::default(), None, None, None)
        .await
        .unwrap();
    let event = events
        .items
        .iter()
        .find(|event| event.action == "trust-enrollment")
        .unwrap();
    assert!(
        event
            .message
            .contains(&format!("route {} revision {}", proxy.id, proxy.revision))
    );
    let created = events
        .items
        .iter()
        .find(|event| event.reason == "created")
        .unwrap();
    assert!(created.message.contains(&format!("route {}", proxy.id)));
    let (identity, check) = check_fixture::capability_binding(&runtime, &owner.id, &trust.id).await;
    let capability = runtime
        .check_managed_identity(&owner.id, &identity, check.clone())
        .await
        .unwrap();
    assert!(
        capability
            .message
            .contains("No private credentials were offered")
    );
    assert_eq!(connections.load(Ordering::SeqCst), 2);
    assert_eq!(authentications.load(Ordering::SeqCst), 0);
    let mut authenticate = check.clone();
    authenticate.authenticate = true;
    let error = runtime
        .check_managed_identity(&owner.id, &identity, authenticate)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("running VM"), "{error:#}");
    assert_eq!(connections.load(Ordering::SeqCst), 2);
    denied.store(true, Ordering::SeqCst);
    assert!(
        runtime
            .credentials()
            .connect_test_ssh_route(&owner.id, &configuration)
            .await
            .is_err()
    );
    assert_eq!(
        connections.load(Ordering::SeqCst),
        2,
        "refused proxy must not retry directly"
    );
    assert!(
        runtime
            .check_managed_identity(&owner.id, &identity, check.clone())
            .await
            .is_err()
    );
    assert_eq!(connections.load(Ordering::SeqCst), 2);
    assert_eq!(authentications.load(Ordering::SeqCst), 0);
    denied.store(false, Ordering::SeqCst);
    let other =
        firemage_queries::add_user(&runtime.db, "other-ssh-owner".into(), None, false, None)
            .await
            .unwrap();
    assert!(
        runtime
            .credentials()
            .connect_test_ssh_route(&other.id, &configuration)
            .await
            .is_err()
    );
    use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
    let mut disabled = owner.clone().into_active_model();
    disabled.disabled = Set(true);
    disabled.update(&runtime.db).await.unwrap();
    assert!(
        runtime
            .credentials()
            .connect_test_ssh_route(&owner.id, &configuration)
            .await
            .is_err()
    );
    assert_eq!(connections.load(Ordering::SeqCst), 2);
    proxy_task.abort();
    server.abort();
}

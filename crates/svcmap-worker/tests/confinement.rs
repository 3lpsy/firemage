use firemage_svcmap::*;
use firemage_svcmap_worker::*;
use std::{
    io,
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
struct TestBroker {
    target: SocketAddr,
    streams: Mutex<Vec<TcpStream>>,
}
#[async_trait::async_trait]
impl Broker for TestBroker {
    async fn connect(&self, route: &str, generation: u64, id: u64) -> io::Result<TcpStream> {
        assert_eq!(generation, 42);
        assert!(uuid::Uuid::parse_str(route).is_ok());
        assert!(id > 0);
        let stream = TcpStream::connect(self.target)?;
        self.streams.lock().unwrap().push(stream.try_clone()?);
        Ok(stream)
    }
    fn release(&self, _: u64) {}
    fn observe(&self, event: ServiceObservation) {
        assert!(event.http.is_none());
    }
}
fn config(udp: bool) -> WorkerConfig {
    let bind = ServiceBind {
        address: "127.0.0.1".parse().unwrap(),
        port: 2222,
    };
    WorkerConfig {
        record_client_addresses: false,
        definition: ServiceMapDefinition {
            alias: "test".into(),
            enabled: true,
            listener: if udp {
                ServiceListener::Udp { bind }
            } else {
                ServiceListener::Tcp { bind }
            },
            routes: vec![ServiceRoute {
                guest_family: Default::default(),
                id: uuid::Uuid::new_v4().to_string(),
                name: "test".into(),
                hostnames: vec![],
                guest_port: 2222,
                backend: ServiceBackend::Plain,
                websocket: false,
            }],
            limits: ServiceLimits::default(),
            monitoring: ServiceMonitoring::Metadata,
        },
        resources: ServiceWorkerLimits {
            require_cgroup: false,
            ..Default::default()
        },
        generation: 42,
        material: TlsMaterial::default(),
        uid: if unsafe { libc::geteuid() } == 0 {
            65534
        } else {
            unsafe { libc::geteuid() }
        },
        gid: if unsafe { libc::getegid() } == 0 {
            65534
        } else {
            unsafe { libc::getegid() }
        },
    }
}
async fn run() -> io::Result<()> {
    let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let broker = Arc::new(TestBroker {
        target: origin.local_addr()?,
        streams: Mutex::new(Vec::new()),
    });
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    let worker = spawn(config(false), Some(listener), broker.clone()).await?;
    assert!(worker.is_running());
    assert_eq!(worker.certificate_expiry(), None);
    let echo = tokio::spawn(async move {
        let (mut stream, _) = origin.accept().await.unwrap();
        let mut data = [0u8; 4];
        stream.read_exact(&mut data).await.unwrap();
        assert_eq!(&data, b"ping");
        stream.write_all(b"pong").await.unwrap();
        let mut end = [0u8; 1];
        assert_eq!(stream.read(&mut end).await.unwrap(), 0);
    });
    let mut client = tokio::net::TcpStream::connect(address).await?;
    client.write_all(b"ping").await?;
    let mut data = [0u8; 4];
    client.read_exact(&mut data).await?;
    assert_eq!(&data, b"pong");
    for stream in broker.streams.lock().unwrap().iter() {
        stream.shutdown(std::net::Shutdown::Both)?;
    }
    let mut end = [0u8; 1];
    assert_eq!(client.read(&mut end).await?, 0);
    echo.await.unwrap();
    worker.shutdown().await;
    assert!(!worker.is_running());
    assert!(tokio::net::TcpStream::connect(address).await.is_err());
    let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let concurrent = Arc::new(TestBroker {
        target: origin.local_addr()?,
        streams: Mutex::new(Vec::new()),
    });
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    let mut parallel_config = config(false);
    parallel_config.definition.limits.max_pending_connects = 32;
    let parallel = spawn(parallel_config, Some(listener), concurrent).await?;
    let echo = tokio::spawn(async move {
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..32 {
            let (mut socket, _) = origin.accept().await.unwrap();
            tasks.spawn(async move {
                let mut bytes = [0; 4];
                socket.read_exact(&mut bytes).await.unwrap();
                socket.write_all(&bytes).await.unwrap();
            });
        }
        while tasks.join_next().await.is_some() {}
    });
    let mut clients = tokio::task::JoinSet::new();
    for index in 0..32u32 {
        clients.spawn(async move {
            let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
            socket.write_all(&index.to_be_bytes()).await.unwrap();
            let mut bytes = [0; 4];
            socket.read_exact(&mut bytes).await.unwrap();
            assert_eq!(bytes, index.to_be_bytes());
        });
    }
    while let Some(result) = clients.join_next().await {
        result.unwrap();
    }
    echo.await.unwrap();
    parallel.shutdown().await;
    let certificate =
        rcgen::generate_simple_self_signed(vec!["worker.example.test".into()]).unwrap();
    let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    let mut secure = config(false);
    secure.definition.routes[0].hostnames = vec!["worker.example.test".into()];
    secure.definition.listener = ServiceListener::TlsStream {
        bind: secure.definition.listener.bind().clone(),
        tls: ServiceFrontendTls {
            identities: vec![ServiceTlsIdentity {
                hostnames: vec!["worker.example.test".into()],
                certificate: ServiceSecretRef {
                    secret: "cert".into(),
                },
                private_key: ServiceSecretRef {
                    secret: "key".into(),
                },
            }],
        },
        alpn: vec![],
    };
    secure
        .material
        .secrets
        .insert("cert".into(), certificate.cert.pem());
    secure
        .material
        .secrets
        .insert("key".into(), certificate.key_pair.serialize_pem());
    let secure_broker = Arc::new(TestBroker {
        target: origin.local_addr()?,
        streams: Mutex::new(Vec::new()),
    });
    let secure = spawn(secure, Some(listener), secure_broker).await?;
    assert!(secure.certificate_expiry().is_some());
    let echo = tokio::spawn(async move {
        let (mut stream, _) = origin.accept().await.unwrap();
        stream.write_all(b"tls").await.unwrap();
    });
    use tokio_rustls::{TlsConnector, rustls};
    let mut roots = rustls::RootCertStore::empty();
    roots.add(certificate.cert.der().clone()).unwrap();
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    let stream = tokio::net::TcpStream::connect(address).await?;
    let mut stream = TlsConnector::from(Arc::new(tls))
        .connect(
            rustls::pki_types::ServerName::try_from("worker.example.test").unwrap(),
            stream,
        )
        .await?;
    let mut bytes = [0; 3];
    stream.read_exact(&mut bytes).await?;
    assert_eq!(&bytes, b"tls");
    echo.await.unwrap();
    secure.shutdown().await;
    let mut udp_config = config(true);
    udp_config.definition.limits.max_udp_datagram_bytes = 65507;
    let udp = spawn(udp_config, None, broker).await?;
    for direction in [DatagramDirection::ToGuest, DatagramDirection::ToClient] {
        assert_eq!(
            udp.datagram(51, direction, b"datagram".to_vec()).await?,
            b"datagram"
        );
    }
    assert_eq!(
        udp.datagram(52, DatagramDirection::ToGuest, vec![255; 65507])
            .await?,
        vec![255; 65507]
    );
    assert!(
        udp.datagram(51, DatagramDirection::ToGuest, vec![0; 65508])
            .await
            .is_err()
    );
    udp.shutdown().await;
    Ok(())
}
fn main() {
    if std::env::args().any(|arg| arg == "--internal-svcmap-worker") {
        if let Err(error) = run_inherited() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let args = libtest_mimic::Arguments::from_args();
    let tests = vec![
        libtest_mimic::Trial::test(
            "worker_confinement_and_datagrams_requires_linux_user_namespaces_and_bwrap",
            || {
                tokio::runtime::Runtime::new()
                    .unwrap()
                    .block_on(async {
                        tokio::time::timeout(std::time::Duration::from_secs(30), run())
                            .await
                            .unwrap()
                    })
                    .map_err(|error| error.to_string().into())
            },
        )
        .with_ignored_flag(true),
    ];
    libtest_mimic::run(&args, tests).exit();
}

#![allow(dead_code)]
use firemage_svcmap::*;
use firemage_svcmap_proxy::*;
use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
pub struct Connect {
    pub destinations: HashMap<String, SocketAddr>,
}
#[async_trait::async_trait]
impl Connector for Connect {
    async fn connect(&self, route: &str, _: u64) -> io::Result<BoxStream> {
        let address = self
            .destinations
            .get(route)
            .ok_or_else(|| io::Error::other("inactive"))?;
        Ok(Box::new(tokio::net::TcpStream::connect(address).await?))
    }
    fn release(&self, _: u64) {}
}
#[derive(Default)]
pub struct Events(pub Mutex<Vec<ServiceObservation>>);
impl EventSink for Events {
    fn observe(&self, event: ServiceObservation) {
        self.0.lock().unwrap().push(event);
    }
}
pub fn route(name: &str, host: &str) -> ServiceRoute {
    ServiceRoute {
        guest_family: Default::default(),
        id: uuid::Uuid::new_v4().to_string(),
        name: name.into(),
        hostnames: if host.is_empty() {
            vec![]
        } else {
            vec![host.into()]
        },
        guest_port: 8080,
        backend: ServiceBackend::Plain,
        websocket: true,
    }
}
pub fn map(listener: ServiceListener, routes: Vec<ServiceRoute>) -> ServiceMapDefinition {
    ServiceMapDefinition {
        alias: "test".into(),
        enabled: true,
        listener,
        routes,
        limits: ServiceLimits::default(),
        monitoring: ServiceMonitoring::Metadata,
    }
}
pub fn bind() -> ServiceBind {
    ServiceBind {
        address: "127.0.0.1".parse().unwrap(),
        port: 8080,
    }
}
pub async fn start(
    definition: ServiceMapDefinition,
    material: TlsMaterial,
    destinations: HashMap<String, SocketAddr>,
) -> (SocketAddr, CancellationToken, Arc<Events>) {
    let tls = Arc::new(PreparedTls::new(&definition, &material).unwrap());
    let cancel = CancellationToken::new();
    let events = Arc::new(Events::default());
    let config = Arc::new(ProxyConfig {
        record_client_addresses: true,
        bandwidth: Arc::new(Bandwidth::new(definition.limits.max_bytes_per_second)),
        definition,
        tls,
        connector: Arc::new(Connect { destinations }),
        sink: events.clone(),
        cancel: cancel.clone(),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        serve(listener, config).await.unwrap();
    });
    (address, cancel, events)
}
pub async fn request(address: SocketAddr, bytes: &[u8]) -> Vec<u8> {
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream.write_all(bytes).await.unwrap();
    let mut output = Vec::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        stream.read_to_end(&mut output),
    )
    .await
    .unwrap()
    .unwrap();
    output
}
pub fn identity(host: &str) -> (ServiceTlsIdentity, TlsMaterial, rcgen::CertifiedKey) {
    let key = rcgen::generate_simple_self_signed(vec![host.into()]).unwrap();
    let identity = ServiceTlsIdentity {
        hostnames: vec![host.into()],
        certificate: ServiceSecretRef {
            secret: "cert".into(),
        },
        private_key: ServiceSecretRef {
            secret: "key".into(),
        },
    };
    let material = TlsMaterial {
        secrets: [
            ("cert".into(), key.cert.pem()),
            ("key".into(), key.key_pair.serialize_pem()),
        ]
        .into(),
    };
    (identity, material, key)
}

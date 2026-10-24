use firemage_egress_proxy::{ClientIdentityConnector, ClientIdentityRequest, EgressManager};
use firemage_outbound::{NoSecrets, transport::Stream};
use std::{collections::BTreeMap, future::Future, pin::Pin, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::mpsc,
};
use tokio_rustls::{
    TlsAcceptor, TlsConnector,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    },
};

pub fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

pub struct Identity {
    pub certificate: CertificateDer<'static>,
    key: Vec<u8>,
}

pub fn identities() -> (CertificateDer<'static>, [Identity; 2]) {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    params.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign];
    let ca = params.self_signed(&key).unwrap();
    let identities = std::array::from_fn(|_| {
        let client_key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ClientAuth];
        params.key_usages = vec![rcgen::KeyUsagePurpose::DigitalSignature];
        Identity {
            certificate: params
                .signed_by(&client_key, &ca, &key)
                .unwrap()
                .der()
                .clone(),
            key: client_key.serialize_der(),
        }
    });
    (ca.der().clone(), identities)
}

pub struct Origin {
    pub port: u16,
    pub certificate: CertificateDer<'static>,
    pub ca_pem: String,
    pub peers: mpsc::Receiver<Vec<u8>>,
    task: tokio::task::JoinHandle<()>,
}

impl Origin {
    pub async fn new(client_ca: Option<CertificateDer<'static>>) -> Self {
        let generated = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
        let builder = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap();
        let builder = if let Some(ca) = client_ca {
            let mut roots = rustls::RootCertStore::empty();
            roots.add(ca).unwrap();
            builder.with_client_cert_verifier(
                rustls::server::WebPkiClientVerifier::builder_with_provider(
                    Arc::new(roots),
                    provider(),
                )
                .build()
                .unwrap(),
            )
        } else {
            builder.with_no_client_auth()
        };
        let config = builder
            .with_single_cert(
                vec![generated.cert.der().clone()],
                PrivatePkcs8KeyDer::from(generated.key_pair.serialize_der()).into(),
            )
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sender, peers) = mpsc::channel(16);
        let task = tokio::spawn(async move {
            let mut tasks = tokio::task::JoinSet::new();
            while let Ok((stream, _)) = listener.accept().await {
                let (acceptor, sender) = (acceptor.clone(), sender.clone());
                tasks.spawn(async move {
                    let Ok(mut stream) = acceptor.accept(stream).await else {
                        return;
                    };
                    let peer = stream
                        .get_ref()
                        .1
                        .peer_certificates()
                        .and_then(|certs| certs.first())
                        .map_or_else(Vec::new, |cert| cert.as_ref().to_vec());
                    let mut head = Vec::new();
                    while !head.ends_with(b"\r\n\r\n") && head.len() < 16384 {
                        let Ok(byte) = stream.read_u8().await else {
                            return;
                        };
                        head.push(byte);
                    }
                    sender.send(peer).await.unwrap();
                    let _ = stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                });
            }
        });
        Self {
            port,
            certificate: generated.cert.der().clone(),
            ca_pem: generated.cert.pem(),
            peers,
            task,
        }
    }

    pub async fn peer(&mut self) -> Vec<u8> {
        tokio::time::timeout(Duration::from_secs(5), self.peers.recv())
            .await
            .unwrap()
            .unwrap()
    }
}

impl Drop for Origin {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct Connector(BTreeMap<String, Arc<rustls::ClientConfig>>);
impl Connector {
    pub fn new(origin: &Origin, identities: [(&str, &Identity); 2]) -> Self {
        Self(
            identities
                .into_iter()
                .map(|(id, identity)| {
                    let mut roots = rustls::RootCertStore::empty();
                    roots.add(origin.certificate.clone()).unwrap();
                    let config = rustls::ClientConfig::builder_with_provider(provider())
                        .with_safe_default_protocol_versions()
                        .unwrap()
                        .with_root_certificates(roots)
                        .with_client_auth_cert(
                            vec![identity.certificate.clone()],
                            PrivatePkcs8KeyDer::from(identity.key.clone()).into(),
                        )
                        .unwrap();
                    (id.into(), Arc::new(config))
                })
                .collect(),
        )
    }
}

impl ClientIdentityConnector for Connector {
    fn connect(
        &self,
        request: ClientIdentityRequest,
        stream: Stream,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<Stream>> + Send>> {
        let config = self.0.get(&request.credential.identity_id).cloned();
        Box::pin(async move {
            let config = config.ok_or_else(|| anyhow::anyhow!("unknown fixture identity"))?;
            let connector = TlsConnector::from(config);
            let name = request.host.try_into()?;
            let tls = tokio::select! {
                _ = request.cancel.cancelled() => anyhow::bail!("fixture revoked"),
                result = connector.connect(name, stream) => result?,
            };
            Ok(Box::new(tls) as Stream)
        })
    }
}

pub fn rule(port: u16, path: &str, identity: Option<&str>) -> serde_json::Value {
    let mut rule = serde_json::json!({
        "host":"credential.virtual.test","rewrite_host":"127.0.0.1","port":port,
        "scheme":"https","path_prefix":path,"upstream":{"mode":"direct"},
        "allowed_ips":["127.0.0.0/8"]
    });
    if let Some(id) = identity {
        rule["client_identity"] = serde_json::json!({"identity_id":id});
    }
    rule
}

pub fn policy(ca: &str, rules: Vec<serde_json::Value>) -> firemage_egress_policy::EgressPolicy {
    serde_json::from_value(serde_json::json!({"http":{"upstream_ca_pem":ca,"rules":rules}}))
        .unwrap()
}

pub async fn register(
    manager: &EgressManager,
    port: u16,
    parts: Vec<firemage_egress_policy::EgressPolicy>,
) {
    let parts = parts
        .into_iter()
        .enumerate()
        .map(|(index, policy)| {
            (
                firemage_egress_policy::PolicyRevision {
                    id: format!("policy-{index}"),
                    revision: 1,
                },
                policy,
            )
        })
        .collect();
    let policy = firemage_egress_policy::compose_policies(parts, port).unwrap();
    manager
        .register(
            "vm",
            "127.0.0.2".parse::<std::net::Ipv4Addr>().unwrap(),
            "127.0.0.1".parse::<std::net::Ipv4Addr>().unwrap(),
            policy,
            Arc::new(NoSecrets),
        )
        .await
        .unwrap();
}

pub fn port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

pub fn client(manager: &EgressManager, port: u16) -> reqwest::Client {
    reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{port}")).unwrap())
        .local_address("127.0.0.2".parse::<std::net::IpAddr>().unwrap())
        .add_root_certificate(
            reqwest::Certificate::from_pem(manager.ca_certificate_pem().as_bytes()).unwrap(),
        )
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap()
}

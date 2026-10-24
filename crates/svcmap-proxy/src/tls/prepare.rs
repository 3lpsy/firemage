use super::verify::PinVerifier;
use crate::{BoxStream, TlsMaterial};
use firemage_svcmap::*;
use std::{collections::BTreeMap, io, sync::Arc};
use tokio_rustls::{
    TlsConnector,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
    },
};

pub struct PreparedTls {
    pub(crate) frontend: Option<Arc<rustls::ServerConfig>>,
    pub(crate) expiry: Option<i64>,
    backend: BTreeMap<String, (ServerName<'static>, Arc<rustls::ClientConfig>)>,
}
impl PreparedTls {
    pub fn new(definition: &ServiceMapDefinition, material: &TlsMaterial) -> anyhow::Result<Self> {
        definition.ensure_valid().map_err(anyhow::Error::msg)?;
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut expiry = None;
        let frontend = if let Some(tls) = definition.listener.tls() {
            let mut resolver = rustls::server::ResolvesServerCertUsingSni::new();
            let mut expiries = BTreeMap::new();
            for identity in &tls.identities {
                let chain = certificates(material, &identity.certificate.secret)?;
                let key = material
                    .secrets
                    .get(&identity.private_key.secret)
                    .ok_or_else(|| anyhow::anyhow!("service private key unavailable"))?;
                let key = PrivateKeyDer::pem_slice_iter(key.as_bytes())
                    .next()
                    .transpose()?
                    .ok_or_else(|| anyhow::anyhow!("service private key missing"))?;
                let certified = rustls::sign::CertifiedKey::from_der(chain, key, &provider)?;
                let (_, leaf) = x509_parser::parse_x509_certificate(certified.cert[0].as_ref())
                    .map_err(|_| anyhow::anyhow!("invalid service certificate"))?;
                anyhow::ensure!(
                    leaf.validity().is_valid(),
                    "service certificate is not currently valid"
                );
                let until = leaf.validity().not_after.timestamp();
                expiry = Some(expiry.map_or(until, |previous: i64| previous.min(until)));
                for host in &identity.hostnames {
                    resolver.add(host, certified.clone())?;
                    expiries.insert(host.clone(), until);
                }
            }
            let mut config = rustls::ServerConfig::builder_with_provider(provider.clone())
                .with_safe_default_protocol_versions()?
                .with_no_client_auth()
                .with_cert_resolver(Arc::new(ExpiringResolver {
                    inner: resolver,
                    expiries,
                }));
            config.alpn_protocols = match &definition.listener {
                ServiceListener::Http { .. } => vec![b"h2".to_vec(), b"http/1.1".to_vec()],
                ServiceListener::TlsStream { alpn, .. } => {
                    alpn.iter().map(|v| v.as_bytes().to_vec()).collect()
                }
                _ => vec![],
            };
            config.max_early_data_size = 0;
            Some(Arc::new(config))
        } else {
            None
        };
        let mut backend = BTreeMap::new();
        for route in &definition.routes {
            if let ServiceBackend::Tls { server_name, trust } = &route.backend {
                let builder = rustls::ClientConfig::builder_with_provider(provider.clone())
                    .with_safe_default_protocol_versions()?;
                let config = match trust {
                    ServiceTlsTrust::System | ServiceTlsTrust::Ca { .. } => {
                        let mut roots = rustls::RootCertStore::empty();
                        match trust {
                            ServiceTlsTrust::System => {
                                roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())
                            }
                            ServiceTlsTrust::Ca { certificate } => {
                                for cert in certificates(material, &certificate.secret)? {
                                    roots.add(cert)?;
                                }
                            }
                            _ => unreachable!(),
                        }
                        builder.with_root_certificates(roots).with_no_client_auth()
                    }
                    _ => {
                        let pin = match trust {
                            ServiceTlsTrust::CertificatePin { sha256 }
                            | ServiceTlsTrust::PublicKeyPin { sha256 } => Some((
                                hex::decode(sha256)?
                                    .try_into()
                                    .map_err(|_| anyhow::anyhow!("invalid TLS pin"))?,
                                matches!(trust, ServiceTlsTrust::PublicKeyPin { .. }),
                            )),
                            _ => None,
                        };
                        builder
                            .dangerous()
                            .with_custom_certificate_verifier(Arc::new(PinVerifier { pin }))
                            .with_no_client_auth()
                    }
                };
                backend.insert(
                    route.id.clone(),
                    (ServerName::try_from(server_name.clone())?, Arc::new(config)),
                );
            }
        }
        Ok(Self {
            frontend,
            expiry,
            backend,
        })
    }
    pub fn certificate_expiry(&self) -> Option<i64> {
        self.expiry
    }
    pub async fn backend(&self, route: &ServiceRoute, stream: BoxStream) -> io::Result<BoxStream> {
        match self.backend.get(&route.id) {
            Some((name, config)) => Ok(Box::new(
                TlsConnector::from(config.clone())
                    .connect(name.clone(), stream)
                    .await
                    .map_err(|_| io::Error::other("guest TLS handshake failed"))?,
            )),
            None => Ok(stream),
        }
    }
}
fn certificates(
    material: &TlsMaterial,
    name: &str,
) -> anyhow::Result<Vec<rustls::pki_types::CertificateDer<'static>>> {
    let pem = material
        .secrets
        .get(name)
        .ok_or_else(|| anyhow::anyhow!("service certificate secret unavailable"))?;
    anyhow::ensure!(pem.len() <= 65536, "service certificate exceeds size limit");
    let certs: Vec<_> = CertificateDer::pem_slice_iter(pem.as_bytes()).collect::<Result<_, _>>()?;
    anyhow::ensure!(
        !certs.is_empty() && certs.len() <= 16,
        "invalid service certificate chain length"
    );
    Ok(certs)
}

#[derive(Debug)]
struct ExpiringResolver {
    inner: rustls::server::ResolvesServerCertUsingSni,
    expiries: BTreeMap<String, i64>,
}
impl rustls::server::ResolvesServerCert for ExpiringResolver {
    fn resolve(
        &self,
        hello: rustls::server::ClientHello<'_>,
    ) -> Option<Arc<rustls::sign::CertifiedKey>> {
        let name = hello.server_name()?.to_ascii_lowercase();
        let expiry = self.expiries.get(&name)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs() as i64;
        if now >= *expiry {
            return None;
        }
        self.inner.resolve(hello)
    }
}

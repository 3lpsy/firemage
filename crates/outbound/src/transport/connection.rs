use anyhow::{Result, ensure};
use firemage_egress_policy::UpstreamProxy;
use firemage_request_signing::SecretResolver;
use std::{net::SocketAddr, sync::Arc};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};
use tokio_rustls::{
    TlsConnector,
    rustls::{
        self,
        pki_types::{CertificateDer, ServerName, pem::PemObject},
    },
};

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
pub type Stream = Box<dyn Io>;

/// Where a forwarded connection goes: an address the host resolved and pinned, or a name
/// the upstream proxy resolves itself.
#[derive(Debug, Clone)]
pub enum Target {
    Address(SocketAddr),
    Name(String, u16),
}
impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Address(address) => write!(f, "{address}"),
            Self::Name(host, port) if host.contains(':') => write!(f, "[{host}]:{port}"),
            Self::Name(host, port) => write!(f, "{host}:{port}"),
        }
    }
}

pub async fn connect(
    target: &Target,
    upstream: Option<&UpstreamProxy>,
    secrets: &dyn SecretResolver,
) -> Result<Stream> {
    let Some(proxy) = upstream else {
        let Target::Address(address) = target else {
            anyhow::bail!("direct connections need a resolved address");
        };
        return Ok(Box::new(TcpStream::connect(*address).await?));
    };
    let resolved = crate::resolve_proxy_credentials(proxy, secrets).await?;
    let proxy = &resolved.proxy;
    let url = url::Url::parse(&proxy.url)?;
    let host = url
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("proxy host missing"))?
        .trim_matches(['[', ']']);
    let port = url.port_or_known_default().unwrap_or(1080);
    let mut stream: Stream = Box::new(TcpStream::connect((host, port)).await?);
    if url.scheme() == "https" {
        stream = tls(stream, host, proxy.ca_pem.as_deref()).await?;
    }
    let credentials = resolved.username.zip(resolved.password);
    if url.scheme() == "socks5" {
        super::upstream::socks5(&mut stream, target, credentials).await?;
    } else {
        super::upstream::http_connect(&mut stream, target, credentials).await?;
    }
    if let Some(lease) = &resolved.lease {
        lease.ensure_current().await?;
    }
    Ok(super::leased::with_lease(stream, resolved.lease))
}

pub fn validate_ca_pem(pem: &str) -> Result<()> {
    roots(Some(pem)).map(|_| ())
}

fn roots(pem: Option<&str>) -> Result<rustls::RootCertStore> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // Host trust applies to all TLS peers; an explicit proxy CA remains scoped to that proxy.
    let native = rustls_native_certs::load_native_certs();
    let (accepted, rejected) = roots.add_parsable_certificates(native.certs);
    if std::env::var_os("SSL_CERT_FILE").is_some() || std::env::var_os("SSL_CERT_DIR").is_some() {
        ensure!(
            native.errors.is_empty() && accepted > 0 && rejected == 0,
            "configured host TLS trust could not be loaded"
        );
    }
    if let Some(pem) = pem {
        let certificates =
            CertificateDer::pem_slice_iter(pem.as_bytes()).collect::<Result<Vec<_>, _>>()?;
        ensure!(!certificates.is_empty(), "CA bundle has no certificates");
        for certificate in certificates {
            roots.add(certificate)?;
        }
    }
    Ok(roots)
}

pub async fn tls(stream: Stream, host: &str, pem: Option<&str>) -> Result<Stream> {
    let roots = roots(pem)?;
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(roots)
    .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Box::new(
        TlsConnector::from(Arc::new(config))
            .connect(ServerName::try_from(host.to_owned())?, stream)
            .await?,
    ))
}

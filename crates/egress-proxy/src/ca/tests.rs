use super::Authority;
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio_rustls::{
    TlsConnector,
    rustls::{
        self, RootCertStore,
        pki_types::{CertificateDer, ServerName, pem::PemObject},
    },
};
use x509_parser16::extensions::ParsedExtension;

/// The subject and authority key ids. Strict X.509 clients, Python's default since 3.13,
/// require both on the CA and the authority id on every leaf.
fn key_ids(der: &[u8]) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let (_, certificate) = x509_parser16::parse_x509_certificate(der).unwrap();
    let mut ids = (None, None);
    for extension in certificate.extensions() {
        match extension.parsed_extension() {
            ParsedExtension::SubjectKeyIdentifier(id) => ids.0 = Some(id.0.to_vec()),
            ParsedExtension::AuthorityKeyIdentifier(id) => {
                ids.1 = id.key_identifier.as_ref().map(|id| id.0.to_vec());
            }
            _ => {}
        }
    }
    ids
}

#[tokio::test]
async fn strict_tls_accepts_issued_dns_ipv4_and_ipv6_certificates_after_reload() {
    let directory = tempfile::tempdir().unwrap();
    let authority = Authority::load(directory.path()).unwrap();
    let fingerprint = authority.fingerprint();
    drop(authority);
    let authority = Authority::load(directory.path()).unwrap();
    assert_eq!(authority.fingerprint(), fingerprint);
    let ca = CertificateDer::from_pem_slice(authority.pem().as_bytes()).unwrap();
    let (_, parsed) = x509_parser16::parse_x509_certificate(&ca).unwrap();
    let constraints = parsed.basic_constraints().unwrap().unwrap();
    assert!(constraints.critical && constraints.value.ca);
    let (ca_id, _) = key_ids(&ca);
    assert!(ca_id.is_some());
    let mut roots = RootCertStore::empty();
    roots.add(ca).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(config));
    for (name, address) in [
        ("localhost", "127.0.0.1"),
        ("127.0.0.1", "127.0.0.1"),
        ("::1", "::1"),
    ] {
        let listener = TcpListener::bind((address, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let acceptor = authority.acceptor(name).unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await?;
            let mut stream = acceptor.accept(stream).await?;
            stream.write_all(b"secured\n").await?;
            stream.shutdown().await
        });
        let client = async {
            let stream = TcpStream::connect((address, port)).await.unwrap();
            let server_name = ServerName::try_from(name).unwrap();
            let mut channel = connector.connect(server_name, stream).await.unwrap();
            let leaf = &channel.get_ref().1.peer_certificates().unwrap()[0];
            assert_eq!(key_ids(leaf).1, ca_id, "{name}");
            let mut secured = [0; 8];
            channel.read_exact(&mut secured).await.unwrap();
            assert_eq!(&secured, b"secured\n");
        };
        tokio::time::timeout(Duration::from_secs(10), client)
            .await
            .unwrap();
        server.await.unwrap().unwrap();
    }
}

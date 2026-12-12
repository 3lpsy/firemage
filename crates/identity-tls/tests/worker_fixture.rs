#![cfg(test)]
#![allow(unsafe_code)]
use firemage_identity_tls::{KeyLoad, Target, TlsWorker};
use firemage_managed_identity_types::TlsRootsMode;
use openssl::{
    asn1::Asn1Time,
    ec::{EcGroup, EcKey},
    hash::MessageDigest,
    nid::Nid,
    pkey::{PKey, Private},
    x509::{
        X509, X509NameBuilder,
        extension::{BasicConstraints, ExtendedKeyUsage, KeyUsage, SubjectAlternativeName},
    },
};
use std::{sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::rustls;

fn main() -> anyhow::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--internal-identity-tls-worker") {
        return firemage_identity_tls::run_inherited();
    }
    let args = firemage_identity_test_support::Arguments::from_args();
    firemage_identity_test_support::run(
        &args,
        vec![firemage_identity_test_support::trial(
            "confined_mutual_tls",
            run_fixture,
        )],
    )
    .exit();
}

fn run_fixture() -> anyhow::Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(async { tokio::time::timeout(Duration::from_secs(45), fixture()).await? })
}
fn key() -> anyhow::Result<PKey<Private>> {
    Ok(PKey::from_ec_key(EcKey::generate(
        EcGroup::from_curve_name(Nid::X9_62_PRIME256V1)?.as_ref(),
    )?)?)
}
fn certificate(
    key: &PKey<Private>,
    ca: Option<(&X509, &PKey<Private>)>,
    client: bool,
) -> anyhow::Result<X509> {
    let mut name = X509NameBuilder::new()?;
    name.append_entry_by_text("CN", "localhost")?;
    let name = name.build();
    let mut builder = X509::builder()?;
    builder.set_version(2)?;
    builder.set_pubkey(key)?;
    builder.set_subject_name(&name)?;
    builder.set_issuer_name(ca.map_or(&*name, |(certificate, _)| certificate.subject_name()))?;
    builder.set_not_before(Asn1Time::days_from_now(0)?.as_ref())?;
    builder.set_not_after(Asn1Time::days_from_now(1)?.as_ref())?;
    let serial = openssl::bn::BigNum::from_u32(if ca.is_none() {
        1
    } else if client {
        2
    } else {
        3
    })?
    .to_asn1_integer()?;
    builder.set_serial_number(&serial)?;
    if ca.is_none() {
        builder.append_extension(BasicConstraints::new().critical().ca().build()?)?;
        builder.append_extension(KeyUsage::new().key_cert_sign().build()?)?;
    } else {
        builder.append_extension(BasicConstraints::new().critical().build()?)?;
        builder.append_extension(KeyUsage::new().digital_signature().build()?)?;
        let mut eku = ExtendedKeyUsage::new();
        if client {
            eku.client_auth();
        } else {
            eku.server_auth();
        }
        builder.append_extension(eku.build()?)?;
        let san = SubjectAlternativeName::new()
            .dns("localhost")
            .build(&builder.x509v3_context(ca.map(|(cert, _)| &**cert), None))?;
        builder.append_extension(san)?;
    }
    builder.sign(ca.map_or(key, |(_, key)| key), MessageDigest::sha256())?;
    Ok(builder.build())
}
fn server_config(
    key: &PKey<Private>,
    cert: &X509,
    ca: &X509,
    required: bool,
) -> anyhow::Result<Arc<rustls::ServerConfig>> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?;
    let builder = if required {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(rustls::pki_types::CertificateDer::from(ca.to_der()?))?;
        builder.with_client_cert_verifier(
            rustls::server::WebPkiClientVerifier::builder_with_provider(
                Arc::new(roots),
                Arc::new(rustls::crypto::ring::default_provider()),
            )
            .build()?,
        )
    } else {
        builder.with_no_client_auth()
    };
    let config = builder.with_single_cert(
        vec![cert.to_der()?.into()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(key.private_key_to_pkcs8()?).into(),
    )?;
    Ok(Arc::new(config))
}
async fn fixture() -> anyhow::Result<()> {
    let ca_key = key()?;
    let ca = certificate(&ca_key, None, false)?;
    let client_key = key()?;
    let client = certificate(&client_key, Some((&ca, &ca_key)), true)?;
    let server_key = key()?;
    let server = certificate(&server_key, Some((&ca, &ca_key)), false)?;
    let target = Target {
        id: "a".repeat(64),
        origin: "https://localhost:443/".into(),
        roots_mode: TlsRootsMode::ProvidedOnly,
        roots_pem: String::from_utf8(ca.to_pem()?)?,
    };
    let worker = TlsWorker::launch(
        unsafe { libc::geteuid() },
        unsafe { libc::getegid() },
        "fixture-tls".into(),
        KeyLoad {
            private_key_pem: String::from_utf8(client_key.private_key_to_pem_pkcs8()?)?.into(),
            certificate_pem: format!(
                "{}{}",
                String::from_utf8(client.to_pem()?)?,
                String::from_utf8(ca.to_pem()?)?
            ),
            targets: vec![target.clone()],
        },
    )
    .await?;
    for required in [true, false] {
        let config = server_config(&server_key, &server, &ca, required)?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await?;
            let mut stream = tokio_rustls::TlsAcceptor::from(config)
                .accept(stream)
                .await?;
            let mut byte = [0];
            let read = stream.read(&mut byte).await?;
            if read > 0 {
                stream.write_all(&byte).await?;
            }
            anyhow::Ok(read)
        });
        let mut tcp = tokio::net::TcpStream::connect(address).await?;
        let (encrypted, worker_fd) = std::os::unix::net::UnixStream::pair()?;
        encrypted.set_nonblocking(true)?;
        let mut encrypted = tokio::net::UnixStream::from_std(encrypted)?;
        let bridge =
            tokio::spawn(
                async move { tokio::io::copy_bidirectional(&mut tcp, &mut encrypted).await },
            );
        let connected = worker.connect(&target.id, worker_fd).await;
        if required {
            let mut stream = connected?;
            stream.write_u8(42).await?;
            anyhow::ensure!(stream.read_u8().await? == 42, "TLS echo failed");
            drop(stream);
            anyhow::ensure!(
                server.await?? == 1,
                "authenticated request was not received"
            );
        } else {
            anyhow::ensure!(
                connected.is_err(),
                "mTLS silently fell back to unauthenticated TLS"
            );
            let result = server.await?;
            anyhow::ensure!(
                result.is_err() || result? == 0,
                "HTTP bytes escaped without client authentication"
            );
        }
        bridge.abort();
        let _ = bridge.await;
    }
    let (stalled, descriptor) = std::os::unix::net::UnixStream::pair()?;
    let canceled = {
        let worker = worker.clone();
        let target = target.id.clone();
        tokio::spawn(async move { worker.connect(&target, descriptor).await })
    };
    tokio::time::sleep(Duration::from_millis(30)).await;
    canceled.abort();
    let _ = canceled.await;
    drop(stalled);
    anyhow::ensure!(
        worker.is_alive(),
        "canceling one handoff killed the shared TLS worker"
    );
    let other_target = Target {
        id: "b".repeat(64),
        ..target.clone()
    };
    let other = TlsWorker::launch(
        unsafe { libc::geteuid() },
        unsafe { libc::getegid() },
        "fixture-other-vm".into(),
        KeyLoad {
            private_key_pem: String::from_utf8(client_key.private_key_to_pem_pkcs8()?)?.into(),
            certificate_pem: format!(
                "{}{}",
                String::from_utf8(client.to_pem()?)?,
                String::from_utf8(ca.to_pem()?)?
            ),
            targets: vec![other_target.clone()],
        },
    )
    .await?;
    let (unused, wrong_descriptor) = std::os::unix::net::UnixStream::pair()?;
    anyhow::ensure!(
        worker
            .connect(&other_target.id, wrong_descriptor)
            .await
            .is_err(),
        "a worker accepted another VM group's target"
    );
    drop(unused);
    let config = server_config(&server_key, &server, &ca, true)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let serving = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await?;
        let mut tls = tokio_rustls::TlsAcceptor::from(config).accept(tcp).await?;
        let mut bytes = [0; 1];
        let result = tls.read(&mut bytes).await;
        anyhow::Ok(result)
    });
    let mut tcp = tokio::net::TcpStream::connect(address).await?;
    let (bridge, descriptor) = std::os::unix::net::UnixStream::pair()?;
    bridge.set_nonblocking(true)?;
    let mut bridge = tokio::net::UnixStream::from_std(bridge)?;
    let transfer =
        tokio::spawn(async move { tokio::io::copy_bidirectional(&mut tcp, &mut bridge).await });
    let mut live = worker.connect(&target.id, descriptor).await?;
    tokio::join!(worker.stop(), worker.stop());
    let mut byte = [0; 1];
    let closed = tokio::time::timeout(Duration::from_secs(2), live.read(&mut byte)).await?;
    anyhow::ensure!(
        closed.is_err() || closed? == 0,
        "revoke left an established TLS session usable"
    );
    let _ = tokio::time::timeout(Duration::from_secs(2), serving).await?;
    transfer.abort();
    let _ = transfer.await;
    anyhow::ensure!(
        other.is_alive(),
        "revoking one VM group stopped another group sharing the key"
    );
    other.stop().await;
    anyhow::ensure!(!worker.is_alive(), "TLS worker survived revocation");
    println!(
        "confined mTLS, explicit CertificateRequest/signature, no-client-auth denial, and revocation passed"
    );
    Ok(())
}

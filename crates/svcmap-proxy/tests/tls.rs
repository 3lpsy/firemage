mod common;
use common::*;
use firemage_svcmap::*;
use firemage_svcmap_proxy::*;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::{
    TlsAcceptor, TlsConnector,
    rustls::{
        self,
        pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer, ServerName},
    },
};
fn client(cert: &rcgen::CertifiedKey) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.cert.der().clone()).unwrap();
    Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth(),
    )
}
fn server(cert: &rcgen::CertifiedKey) -> TlsAcceptor {
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![cert.cert.der().clone()],
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der())),
    )
    .unwrap();
    TlsAcceptor::from(Arc::new(config))
}
#[tokio::test]
async fn tls_frontend_routes_sni_and_rejects_http_domain_fronting() {
    let (identity, material, cert) = identity("app.example.test");
    let route = route("app", "app.example.test");
    let definition = map(
        ServiceListener::Http {
            bind: bind(),
            tls: Some(ServiceFrontendTls {
                identities: vec![identity],
            }),
        },
        vec![route],
    );
    let (address, cancel, _) = start(definition, material, Default::default()).await;
    let stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let mut tls = TlsConnector::from(client(&cert))
        .connect(ServerName::try_from("app.example.test").unwrap(), stream)
        .await
        .unwrap();
    tls.write_all(b"GET / HTTP/1.1\r\nHost: other.example.test\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut result = Vec::new();
    let _ = tls.read_to_end(&mut result).await;
    assert!(result.starts_with(b"HTTP/1.1 421"));
    cancel.cancel();
}
#[tokio::test]
async fn private_ca_certificate_and_spki_pins_verify_guest_identity() {
    let cert =
        rcgen::generate_simple_self_signed(vec!["guest.example.test".into(), "127.0.0.1".into()])
            .unwrap();
    let certificate_pin = hex::encode(Sha256::digest(cert.cert.der().as_ref()));
    let (_, parsed) = x509_parser::parse_x509_certificate(cert.cert.der().as_ref()).unwrap();
    let public_key_pin = hex::encode(Sha256::digest(parsed.public_key().raw));
    let choices = [
        (
            ServiceTlsTrust::CertificatePin {
                sha256: certificate_pin.clone(),
            },
            "127.0.0.1",
            true,
        ),
        (ServiceTlsTrust::System, "guest.example.test", false),
        (
            ServiceTlsTrust::Ca {
                certificate: ServiceSecretRef {
                    secret: "ca".into(),
                },
            },
            "guest.example.test",
            true,
        ),
        (
            ServiceTlsTrust::CertificatePin {
                sha256: certificate_pin.clone(),
            },
            "guest.example.test",
            true,
        ),
        (
            ServiceTlsTrust::PublicKeyPin {
                sha256: public_key_pin,
            },
            "guest.example.test",
            true,
        ),
        (
            ServiceTlsTrust::CertificatePin {
                sha256: certificate_pin,
            },
            "wrong.example.test",
            false,
        ),
        (
            ServiceTlsTrust::CertificatePin {
                sha256: "00".repeat(32),
            },
            "guest.example.test",
            false,
        ),
        (ServiceTlsTrust::Insecure, "wrong.example.test", true),
    ];
    for (trust, name, success) in choices {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let acceptor = server(&cert);
        let task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            if let Ok(mut tls) = acceptor.accept(stream).await {
                let _ = tls.write_all(b"ok").await;
            }
        });
        let mut route = route("backend", "");
        route.websocket = false;
        route.backend = ServiceBackend::Tls {
            server_name: name.into(),
            trust,
        };
        let definition = map(ServiceListener::Tcp { bind: bind() }, vec![route.clone()]);
        let material = TlsMaterial {
            secrets: [("ca".into(), cert.cert.pem())].into(),
        };
        let tls = PreparedTls::new(&definition, &material).unwrap();
        let raw = tokio::net::TcpStream::connect(addr).await.unwrap();
        let result = tls.backend(&route, Box::new(raw)).await;
        assert_eq!(result.is_ok(), success, "{name} {:?}", route.backend);
        if let Ok(mut stream) = result {
            let mut bytes = [0; 2];
            stream.read_exact(&mut bytes).await.unwrap();
            assert_eq!(&bytes, b"ok");
        }
        task.await.unwrap();
    }
}
#[tokio::test]
async fn sni_passthrough_preserves_fragmented_client_hello_bytes() {
    let (_, _, cert) = identity("guest.example.test");
    let mut client = rustls::ClientConnection::new(
        client(&cert),
        ServerName::try_from("guest.example.test").unwrap(),
    )
    .unwrap();
    let mut hello = Vec::new();
    client.write_tls(&mut hello).unwrap();
    let mut fragmented = Vec::new();
    for chunk in hello[5..].chunks(17) {
        fragmented.extend_from_slice(&hello[..3]);
        fragmented.extend_from_slice(&(chunk.len() as u16).to_be_bytes());
        fragmented.extend_from_slice(chunk);
    }
    let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let destination = origin.local_addr().unwrap();
    let mut route = route("guest", "guest.example.test");
    route.websocket = false;
    let (address, cancel, _) = start(
        map(
            ServiceListener::TlsPassthrough { bind: bind() },
            vec![route.clone()],
        ),
        TlsMaterial::default(),
        [(route.id, destination)].into(),
    )
    .await;
    let expected = fragmented.clone();
    let task = tokio::spawn(async move {
        let (mut stream, _) = origin.accept().await.unwrap();
        let mut got = vec![0; expected.len()];
        stream.read_exact(&mut got).await.unwrap();
        assert_eq!(got, expected);
        stream.write_all(b"ok").await.unwrap();
    });
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    for chunk in fragmented.chunks(3) {
        stream.write_all(chunk).await.unwrap();
    }
    let mut bytes = [0; 2];
    stream.read_exact(&mut bytes).await.unwrap();
    assert_eq!(&bytes, b"ok");
    stream.shutdown().await.unwrap();
    task.await.unwrap();
    cancel.cancel();
}
#[test]
fn frontend_rejects_wrong_secret_pair_and_missing_hostname_coverage() {
    let (identity, mut material, _) = identity("app.example.test");
    let other = rcgen::generate_simple_self_signed(vec!["other.example.test".into()]).unwrap();
    let route = route("app", "app.example.test");
    let definition = map(
        ServiceListener::Http {
            bind: bind(),
            tls: Some(ServiceFrontendTls {
                identities: vec![identity],
            }),
        },
        vec![route],
    );
    material
        .secrets
        .insert("key".into(), other.key_pair.serialize_pem());
    assert!(PreparedTls::new(&definition, &material).is_err());
}

#[tokio::test]
async fn tls_stream_routes_separate_certificates_to_separate_guest_streams() {
    let (first_identity, mut material, first_cert) = identity("one.example.test");
    let (mut second_identity, second_material, second_cert) = identity("two.example.test");
    second_identity.certificate.secret = "cert-two".into();
    second_identity.private_key.secret = "key-two".into();
    material
        .secrets
        .insert("cert-two".into(), second_material.secrets["cert"].clone());
    material
        .secrets
        .insert("key-two".into(), second_material.secrets["key"].clone());
    let mut first = route("one", "one.example.test");
    first.websocket = false;
    let mut second = route("two", "two.example.test");
    second.websocket = false;
    let one = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let two = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let destinations = [
        (first.id.clone(), one.local_addr().unwrap()),
        (second.id.clone(), two.local_addr().unwrap()),
    ]
    .into();
    let definition = map(
        ServiceListener::TlsStream {
            bind: bind(),
            tls: ServiceFrontendTls {
                identities: vec![first_identity, second_identity],
            },
            alpn: vec![],
        },
        vec![first, second],
    );
    let (address, cancel, _) = start(definition, material, destinations).await;
    let one = tokio::spawn(async move {
        let (mut stream, _) = one.accept().await.unwrap();
        stream.write_all(b"one").await.unwrap();
    });
    let two = tokio::spawn(async move {
        let (mut stream, _) = two.accept().await.unwrap();
        stream.write_all(b"two").await.unwrap();
    });
    for (name, cert, expected) in [
        ("one.example.test", &first_cert, b"one"),
        ("two.example.test", &second_cert, b"two"),
    ] {
        let stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let mut stream = TlsConnector::from(client(cert))
            .connect(ServerName::try_from(name).unwrap(), stream)
            .await
            .unwrap();
        let mut data = [0; 3];
        stream.read_exact(&mut data).await.unwrap();
        assert_eq!(&data, expected);
    }
    one.await.unwrap();
    two.await.unwrap();
    cancel.cancel();
}

#[tokio::test]
async fn https_http2_routes_to_http1_backend() {
    use bytes::Bytes;
    use http_body_util::{BodyExt, Full};
    use hyper_util::rt::{TokioExecutor, TokioIo};
    let (identity, material, cert) = identity("app.example.test");
    let route = route("app", "app.example.test");
    let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = origin.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (mut stream, _) = origin.accept().await.unwrap();
        let mut request = [0; 8192];
        let n = stream.read(&mut request).await.unwrap();
        assert!(request[..n].starts_with(b"GET /h2 HTTP/1.1"));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nh2")
            .await
            .unwrap();
    });
    let definition = map(
        ServiceListener::Http {
            bind: bind(),
            tls: Some(ServiceFrontendTls {
                identities: vec![identity],
            }),
        },
        vec![route.clone()],
    );
    let (address, cancel, _) = start(definition, material, [(route.id, target)].into()).await;
    let mut configuration = (*client(&cert)).clone();
    configuration.alpn_protocols = vec![b"h2".to_vec()];
    let stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let tls = TlsConnector::from(Arc::new(configuration))
        .connect(ServerName::try_from("app.example.test").unwrap(), stream)
        .await
        .unwrap();
    let (mut sender, connection) =
        hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(tls))
            .await
            .unwrap();
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let request = hyper::Request::builder()
        .uri("https://app.example.test/h2")
        .body(Full::new(Bytes::new()))
        .unwrap();
    let response = sender.send_request(request).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.into_body().collect().await.unwrap().to_bytes(),
        "h2"
    );
    task.await.unwrap();
    cancel.cancel();
}

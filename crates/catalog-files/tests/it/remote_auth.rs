use firemage_asset_http::AssetRequestAuth;
use firemage_catalog_files::Directory;
use firemage_outbound::{ClientPolicy, ConnectionAuthorizer, PublicResolver, RoutedClient};
use firemage_request_signing::SecretResolver;
use firemage_wire::{
    AssetBasicAuth, AssetHeaderValue, AssetSigv4Auth, AssetSourceAuth, DestinationDns,
};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::{TlsAcceptor, rustls};

const BODY: &[u8] = b"downloaded content";

struct Secrets(BTreeMap<&'static str, &'static str>);
#[async_trait::async_trait]
impl SecretResolver for Secrets {
    async fn resolve(
        &self,
        name: &str,
    ) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        self.0
            .get(name)
            .map(|value| (*value).to_owned().into())
            .ok_or_else(|| anyhow::anyhow!("missing fixture secret"))
    }
}

struct Authorized;
#[async_trait::async_trait]
impl ConnectionAuthorizer for Authorized {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

#[derive(Debug)]
struct Request {
    target: String,
    headers: BTreeMap<String, String>,
}

struct Server {
    url: String,
    ca: String,
    task: Option<tokio::task::JoinHandle<Vec<Request>>>,
}
impl Drop for Server {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

impl Server {
    async fn start() -> Self {
        let certificate = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let ca = certificate.cert.pem();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate.cert.der().clone()],
            rustls::pki_types::PrivateKeyDer::Pkcs8(certificate.key_pair.serialize_der().into()),
        )
        .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let other = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "https://localhost:{}/start?z=2&a=1",
            origin.local_addr().unwrap().port()
        );
        let other_url = format!(
            "https://localhost:{}/bytes",
            other.local_addr().unwrap().port()
        );
        let task = tokio::spawn(async move {
            let mut requests = Vec::new();
            for (listener, location) in [
                (&origin, Some("/artifact.bin?part=2&name=sample")),
                (&origin, Some(other_url.as_str())),
                (&other, None),
            ] {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = acceptor.accept(socket).await.unwrap();
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(stream.read_u8().await.unwrap());
                    assert!(head.len() <= 16 * 1024, "fixture header limit");
                }
                let head = String::from_utf8(head).unwrap();
                let mut lines = head.lines();
                let mut request_line = lines.next().unwrap().split_whitespace();
                assert_eq!(request_line.next(), Some("GET"));
                let target = request_line.next().unwrap().to_owned();
                let headers = lines
                    .filter(|line| !line.is_empty())
                    .map(|line| {
                        let (name, value) = line.split_once(':').unwrap();
                        (name.to_ascii_lowercase(), value.trim().to_owned())
                    })
                    .collect();
                requests.push(Request { target, headers });
                let response = match location {
                    Some(location) => format!(
                        "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    ),
                    None => format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        BODY.len()
                    ),
                };
                stream.write_all(response.as_bytes()).await.unwrap();
                if location.is_none() {
                    stream.write_all(BODY).await.unwrap();
                }
                stream.shutdown().await.unwrap();
            }
            requests
        });
        Self {
            url,
            ca,
            task: Some(task),
        }
    }
}

async fn download(config: AssetSourceAuth, secrets: Secrets) -> Vec<Request> {
    let mut server = Server::start().await;
    let captured = secrets.resolve_batch(&config.secret_names()).await.unwrap();
    let auth = AssetRequestAuth::new(&server.url, config, captured.clone()).unwrap();
    let client = RoutedClient::new(
        ClientPolicy {
            timeout: Duration::from_secs(15),
            ..Default::default()
        },
        DestinationDns::Server,
        PublicResolver::new(&["localhost".into()]),
        Default::default(),
        Arc::new(captured),
        Arc::new(Authorized),
        Some(server.ca.clone()),
    )
    .unwrap();
    let root = tempfile::tempdir().unwrap();
    let catalog = Directory::open(root.path(), 0, 1024).unwrap();
    let result = catalog
        .download_authenticated(&server.url, None, &client, Some(&auth))
        .await
        .unwrap();
    assert_eq!(std::fs::read(result.file.path()).unwrap(), BODY);
    let requests = server.task.take().unwrap().await.unwrap();
    assert_eq!(
        requests
            .iter()
            .map(|request| request.target.as_str())
            .collect::<Vec<_>>(),
        [
            "/start?z=2&a=1",
            "/artifact.bin?part=2&name=sample",
            "/bytes"
        ]
    );
    assert_eq!(requests[0].headers["host"], requests[1].headers["host"]);
    assert_ne!(requests[1].headers["host"], requests[2].headers["host"]);
    requests
}

fn headers() -> BTreeMap<String, AssetHeaderValue> {
    BTreeMap::from([(
        "x-origin-token".into(),
        AssetHeaderValue {
            secret: "token".into(),
            prefix: "Token ".into(),
        },
    )])
}

fn assert_no_credentials(request: &Request) {
    for header in [
        "authorization",
        "x-origin-token",
        "x-amz-date",
        "x-amz-security-token",
        "x-amz-content-sha256",
    ] {
        assert!(
            !request.headers.contains_key(header),
            "cross-origin request contains {header}"
        );
    }
}

#[tokio::test]
async fn basic_and_custom_headers_follow_same_origin_redirects_but_never_cross_ports() {
    let requests = download(
        AssetSourceAuth {
            basic: Some(AssetBasicAuth {
                username_secret: "username".into(),
                password_secret: "password".into(),
            }),
            headers: headers(),
            ..Default::default()
        },
        Secrets(BTreeMap::from([
            ("username", "fixture"),
            ("password", "password"),
            ("token", "private-token"),
        ])),
    )
    .await;
    for request in &requests[..2] {
        assert_eq!(
            request.headers["authorization"],
            "Basic Zml4dHVyZTpwYXNzd29yZA=="
        );
        assert_eq!(request.headers["x-origin-token"], "Token private-token");
    }
    assert_no_credentials(&requests[2]);
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).unwrap();
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

// Reconstruct the observed GET independently of the production signing adapter.
fn assert_sigv4(request: &Request) {
    let fields: BTreeMap<_, _> = request.headers["authorization"]
        .strip_prefix("AWS4-HMAC-SHA256 ")
        .unwrap()
        .split(", ")
        .map(|part| part.split_once('=').unwrap())
        .collect();
    let (access_key, scope) = fields["Credential"].split_once('/').unwrap();
    assert_eq!(access_key, "AKIDEXAMPLE");
    let timestamp = &request.headers["x-amz-date"];
    assert_eq!(
        scope,
        format!("{}/us-east-1/s3/aws4_request", &timestamp[..8])
    );
    let signed = fields["SignedHeaders"];
    assert_eq!(
        signed,
        "host;x-amz-content-sha256;x-amz-date;x-amz-security-token;x-origin-token"
    );
    let canonical_headers = signed
        .split(';')
        .map(|name| format!("{name}:{}\n", request.headers[name]))
        .collect::<String>();
    let (path, query) = request.target.split_once('?').unwrap();
    let mut query: Vec<_> = query.split('&').collect();
    query.sort_unstable();
    let empty_body = hex::encode(Sha256::digest(b""));
    assert_eq!(request.headers["x-amz-content-sha256"], empty_body);
    assert_eq!(request.headers["x-amz-security-token"], "fixture-session");
    assert_eq!(request.headers["x-origin-token"], "Token private-token");
    let canonical = format!(
        "GET\n{path}\n{}\n{canonical_headers}\n{signed}\n{empty_body}",
        query.join("&")
    );
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{timestamp}\n{scope}\n{}",
        hex::encode(Sha256::digest(canonical.as_bytes()))
    );
    let date_key = hmac(b"AWS4fixture-signing-secret", &timestamp.as_bytes()[..8]);
    let region_key = hmac(&date_key, b"us-east-1");
    let service_key = hmac(&region_key, b"s3");
    let signing_key = hmac(&service_key, b"aws4_request");
    assert_eq!(
        fields["Signature"],
        hex::encode(hmac(&signing_key, string_to_sign.as_bytes()))
    );
}

#[tokio::test]
async fn sigv4_resigns_the_redirected_path_and_query_and_strips_credentials_cross_origin() {
    let requests = download(
        AssetSourceAuth {
            sigv4: Some(AssetSigv4Auth {
                region: "us-east-1".into(),
                service: "s3".into(),
                access_key_secret: "access".into(),
                secret_key_secret: "secret".into(),
                session_token_secret: Some("session".into()),
            }),
            headers: headers(),
            ..Default::default()
        },
        Secrets(BTreeMap::from([
            ("access", "AKIDEXAMPLE"),
            ("secret", "fixture-signing-secret"),
            ("session", "fixture-session"),
            ("token", "private-token"),
        ])),
    )
    .await;
    assert_sigv4(&requests[0]);
    assert_sigv4(&requests[1]);
    assert_ne!(
        requests[0].headers["authorization"],
        requests[1].headers["authorization"]
    );
    assert_no_credentials(&requests[2]);
}

use crate::{ClientPolicy, ConnectionAuthorizer, NoSecrets, PublicResolver, RoutedClient};
use firemage_outbound_types::{DelegatedHosts, DestinationDns};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

struct Authorization(AtomicBool);
#[async_trait::async_trait]
impl ConnectionAuthorizer for Authorization {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.0.load(Ordering::Acquire),
            "fixture authorization revoked"
        );
        Ok(())
    }
}

async fn headers(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        bytes.push(stream.read_u8().await.unwrap());
        assert!(bytes.len() <= 65536);
    }
    String::from_utf8(bytes).unwrap()
}

fn grant() -> DelegatedHosts {
    DelegatedHosts::new(vec!["origin.invalid".into()]).unwrap()
}

fn client(
    address: std::net::SocketAddr,
    dns: DestinationDns,
    timeout: std::time::Duration,
    authorization: Arc<Authorization>,
) -> RoutedClient {
    RoutedClient::new(
        ClientPolicy {
            proxy: Some(firemage_egress_policy::UpstreamProxy {
                ca_secret: None,
                udp: None,
                delegated_dns_hosts: Default::default(),
                url: format!("http://{address}"),
                dns,
                username: None,
                password: None,
                ca_pem: None,
            }),
            require_proxy: true,
            timeout,
            ..Default::default()
        },
        dns,
        PublicResolver::new(&["localhost".into()]),
        grant(),
        Arc::new(NoSecrets),
        authorization,
        None,
    )
    .unwrap()
}

fn request(url: &str) -> reqwest::Request {
    reqwest::Request::new(reqwest::Method::GET, url.parse().unwrap())
}

#[tokio::test]
async fn remote_dns_uses_hostname_connect_and_original_http_host_without_local_lookup() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let route = client(
        listener.local_addr().unwrap(),
        DestinationDns::Proxy,
        std::time::Duration::from_secs(5),
        Arc::new(Authorization(AtomicBool::new(false))),
    );
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let connect = headers(&mut socket).await;
        socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
        let get = headers(&mut socket).await;
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
            .await
            .unwrap();
        (connect, get)
    });
    let response = route
        .execute(request("http://origin.invalid/data"))
        .await
        .unwrap();
    assert_eq!(response.text().await.unwrap(), "ok");
    let (connect, get) = server.await.unwrap();
    assert!(connect.starts_with("CONNECT origin.invalid:80 HTTP/1.1\r\n"));
    assert!(get.starts_with("GET /data HTTP/1.1\r\n"));
    assert!(
        get.to_ascii_lowercase()
            .contains("host: origin.invalid\r\n")
    );
}

#[tokio::test]
async fn server_dns_connects_approved_address_and_a_denial_never_falls_back_to_origin() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = origin.local_addr().unwrap().port();
    let route = client(
        listener.local_addr().unwrap(),
        DestinationDns::Server,
        std::time::Duration::from_secs(5),
        Arc::new(Authorization(AtomicBool::new(false))),
    );
    let proxy = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let connect = headers(&mut socket).await;
        socket
            .write_all(b"HTTP/1.1 403 proxy-canary\r\nX-Reason: proxy-canary\r\n\r\n")
            .await
            .unwrap();
        connect
    });
    let error = route
        .execute(request(&format!("http://localhost:{port}/data")))
        .await
        .err()
        .unwrap();
    // The status number survives; the proxy's own reason text does not.
    assert_eq!(
        format!("{error:#}"),
        "upstream proxy refused CONNECT with HTTP 403"
    );
    let connect = proxy.await.unwrap();
    assert!(
        connect.starts_with(&format!("CONNECT 127.0.0.1:{port} "))
            || connect.starts_with(&format!("CONNECT [::1]:{port} ")),
        "{connect}"
    );
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), origin.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_streaming_body_keeps_the_original_deadline_and_closes_the_driver() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let route = client(
        listener.local_addr().unwrap(),
        DestinationDns::Proxy,
        std::time::Duration::from_millis(250),
        Arc::new(Authorization(AtomicBool::new(false))),
    );
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        headers(&mut socket).await;
        socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
        headers(&mut socket).await;
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nx")
            .await
            .unwrap();
        let mut read = [0u8; 1];
        tokio::time::timeout(std::time::Duration::from_secs(2), socket.read(&mut read))
            .await
            .unwrap()
            .unwrap()
    });
    let response = route
        .execute(request("http://origin.invalid/data"))
        .await
        .unwrap();
    assert!(response.bytes().await.is_err());
    assert_eq!(server.await.unwrap(), 0);
}

#[tokio::test]
async fn revocation_cancels_a_blocked_response_body() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let authorization = Arc::new(Authorization(AtomicBool::new(false)));
    let route = client(
        listener.local_addr().unwrap(),
        DestinationDns::Proxy,
        std::time::Duration::from_secs(10),
        authorization.clone(),
    );
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        headers(&mut socket).await;
        socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
        headers(&mut socket).await;
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nx")
            .await
            .unwrap();
        let mut read = [0u8; 1];
        tokio::time::timeout(std::time::Duration::from_secs(2), socket.read(&mut read))
            .await
            .unwrap()
            .unwrap()
    });
    let response = route
        .execute(request("http://origin.invalid/data"))
        .await
        .unwrap();
    authorization.0.store(true, Ordering::Release);
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(2), response.bytes())
            .await
            .unwrap()
            .is_err()
    );
    assert_eq!(server.await.unwrap(), 0);
}

#[tokio::test]
async fn proxy_dns_requires_destination_delegation_and_rejects_literal_metadata() {
    let resolver = PublicResolver::new(&["169.254.169.254".into(), "fd00:ec2::254".into()]);
    for (host, delegation) in [
        ("origin.invalid", DelegatedHosts::default()),
        ("other.invalid", grant()),
        ("169.254.169.254", grant()),
        ("fd00:ec2::254", grant()),
        ("[fd00:ec2::254]", grant()),
        ("metadata.google.internal", grant()),
    ] {
        assert!(
            crate::destination_targets(host, 80, DestinationDns::Proxy, &resolver, &delegation)
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn managed_stream_revocation_closes_proxy_tunnel_during_blocked_read() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let authorization = Arc::new(Authorization(AtomicBool::new(false)));
    let route = client(
        listener.local_addr().unwrap(),
        DestinationDns::Proxy,
        std::time::Duration::from_secs(5),
        authorization.clone(),
    );
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        assert!(
            headers(&mut socket)
                .await
                .starts_with("CONNECT origin.invalid:22 HTTP/1.1\r\n")
        );
        socket
            .write_all(b"HTTP/1.1 200 OK\r\n\r\nSSH-2.0-fixture\r\n")
            .await
            .unwrap();
        let mut byte = [0u8];
        tokio::time::timeout(std::time::Duration::from_secs(3), socket.read(&mut byte))
            .await
            .unwrap()
            .unwrap()
    });
    let mut stream = route.connect_stream("origin.invalid", 22).await.unwrap();
    let mut banner = vec![0; b"SSH-2.0-fixture\r\n".len()];
    stream.read_exact(&mut banner).await.unwrap();
    authorization.0.store(true, Ordering::Release);
    let mut byte = [0u8];
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(3), stream.read(&mut byte))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    assert_eq!(server.await.unwrap(), 0);
}

#[tokio::test]
async fn established_stream_outlives_setup_timeout_but_obeys_credential_expiry() {
    use std::time::Duration;
    for expires in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut route = client(
            listener.local_addr().unwrap(),
            DestinationDns::Proxy,
            Duration::from_secs(1),
            Arc::new(Authorization(AtomicBool::new(false))),
        );
        if expires {
            route = route.with_deadline(tokio::time::Instant::now() + Duration::from_secs(1));
        }
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            headers(&mut socket).await;
            socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
            let (mut reader, mut writer) = socket.split();
            tokio::io::copy(&mut reader, &mut writer).await.unwrap();
        });
        let mut stream = route.connect_stream("origin.invalid", 22).await.unwrap();
        tokio::time::sleep(Duration::from_millis(1100)).await;
        if expires {
            let mut byte = [0];
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(1), stream.read(&mut byte))
                    .await
                    .unwrap()
                    .unwrap(),
                0
            );
        } else {
            stream.write_all(b"still-authorized").await.unwrap();
            let mut echoed = [0; 16];
            tokio::time::timeout(Duration::from_secs(1), stream.read_exact(&mut echoed))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(&echoed, b"still-authorized");
        }
        drop(stream);
        tokio::time::timeout(Duration::from_secs(1), server)
            .await
            .unwrap()
            .unwrap();
    }
}

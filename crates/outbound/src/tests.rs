use super::*;
use firemage_egress_policy::UpstreamProxy;
use firemage_request_signing::SecretResolver;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
struct NoSecrets;
#[async_trait::async_trait]
impl SecretResolver for NoSecrets {
    async fn resolve(&self, _: &str) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        anyhow::bail!("no secret")
    }
}
#[tokio::test]
async fn configured_proxy_is_used_and_never_bypassed() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buffer = vec![0; 4096];
        let count = stream.read(&mut buffer).await.unwrap();
        let request = String::from_utf8_lossy(&buffer[..count]).into_owned();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await
            .unwrap();
        request
    });
    let policy = ClientPolicy {
        proxy: Some(UpstreamProxy {
            ca_secret: None,
            udp: None,
            delegated_dns_hosts: Default::default(),
            dns: firemage_egress_policy::DestinationDns::Proxy,
            url: format!("http://{address}"),
            username: None,
            password: None,
            ca_pem: None,
        }),
        require_proxy: true,
        ..Default::default()
    };
    let client = client(&policy, &NoSecrets).await.unwrap();
    assert_eq!(
        client
            .get("http://unresolvable.invalid/data")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "ok"
    );
    assert!(
        task.await
            .unwrap()
            .starts_with("GET http://unresolvable.invalid/data HTTP/1.1")
    );
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin_address = origin.local_addr().unwrap();
    assert!(
        client
            .get(format!("http://{origin_address}/data"))
            .send()
            .await
            .is_err()
    );
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), origin.accept())
            .await
            .is_err()
    );
    let mut pinned_policy = policy.clone();
    pinned_policy
        .resolved
        .insert("origin.invalid".into(), vec![origin_address]);
    assert!(
        send_pinned(
            &url::Url::parse(&format!(
                "http://origin.invalid:{}/data",
                origin_address.port()
            ))
            .unwrap(),
            reqwest::Method::GET,
            Default::default(),
            vec![],
            &pinned_policy,
            &NoSecrets,
        )
        .await
        .is_err()
    );
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), origin.accept())
            .await
            .is_err()
    );
    assert!(
        super::client(
            &ClientPolicy {
                require_proxy: true,
                ..Default::default()
            },
            &NoSecrets
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn pinned_destination_survives_http_proxy_routing() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut data = Vec::new();
        while !data.ends_with(b"\r\n\r\n") {
            data.push(stream.read_u8().await.unwrap());
        }
        assert!(String::from_utf8_lossy(&data).starts_with("CONNECT 192.0.2.10:80 HTTP/1.1\r\n"));
        stream
            .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
            .await
            .unwrap();
        data.clear();
        while !data.ends_with(b"\r\n\r\n") {
            data.push(stream.read_u8().await.unwrap());
        }
        let request = String::from_utf8_lossy(&data);
        assert!(request.starts_with("GET /data HTTP/1.1"));
        assert!(request.contains("host: unresolvable.invalid"));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await
            .unwrap();
    });
    let policy = ClientPolicy {
        proxy: Some(UpstreamProxy {
            ca_secret: None,
            udp: None,
            delegated_dns_hosts: Default::default(),
            dns: firemage_egress_policy::DestinationDns::Proxy,
            url: format!("http://{proxy}"),
            username: None,
            password: None,
            ca_pem: None,
        }),
        require_proxy: true,
        resolved: std::collections::BTreeMap::from([(
            "unresolvable.invalid".into(),
            vec!["192.0.2.10:80".parse().unwrap()],
        )]),
        ..Default::default()
    };
    let response = send_pinned(
        &url::Url::parse("http://unresolvable.invalid/data").unwrap(),
        reqwest::Method::GET,
        Default::default(),
        vec![],
        &policy,
        &NoSecrets,
    )
    .await
    .unwrap();
    assert_eq!(response.text().await.unwrap(), "ok");
    task.await.unwrap();
}

// Server downloads never reach loopback or private hosts unless an operator allowlists them.
#[tokio::test]
async fn public_resolver_refuses_private_destinations_unless_allowlisted() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buffer = vec![0; 4096];
        let _ = stream.read(&mut buffer).await.unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await
            .unwrap();
    });
    let client = |resolver: PublicResolver| {
        reqwest::Client::builder()
            .no_proxy()
            .dns_resolver(std::sync::Arc::new(resolver))
            .build()
            .unwrap()
    };
    let url = format!("http://localhost:{port}/");
    let denied = client(PublicResolver::default()).get(&url).send().await;
    assert!(denied.is_err());
    let allowed = client(PublicResolver::new(&["LocalHost".into()]))
        .get(&url)
        .send()
        .await
        .unwrap();
    assert_eq!(allowed.text().await.unwrap(), "ok");
    task.await.unwrap();
    let resolver = PublicResolver::new(&["10.0.0.5".into()]);
    for host in ["127.0.0.1", "[::1]", "169.254.169.254", "192.168.1.1"] {
        assert!(resolver.ensure_literal(host).is_err(), "{host}");
    }
    for host in ["10.0.0.5", "1.1.1.1", "registry.example.com"] {
        resolver.ensure_literal(host).unwrap();
    }
}

// Globs match names below their literal suffix only, never the apex or an IP literal.
#[tokio::test]
async fn public_resolver_globs_allow_matching_names_and_never_ips() {
    let private: std::net::SocketAddr = "10.0.0.5:443".parse().unwrap();
    let public: std::net::SocketAddr = "93.184.215.14:443".parse().unwrap();
    let resolver = PublicResolver::new(&["*.Example.Internal".into(), "10.*".into()]);
    for host in [
        "storage.example.internal",
        "a.b.EXAMPLE.internal",
        "storage.example.internal.",
    ] {
        resolver.ensure_addresses(host, &[private]).unwrap();
    }
    for host in [
        "example.internal",
        "storage.example.internal.evil.com",
        "other.internal",
        "10.0.0.5",
    ] {
        assert!(
            resolver.ensure_addresses(host, &[private]).is_err(),
            "{host}"
        );
    }
    assert!(resolver.ensure_literal("10.0.0.5").is_err());
    assert!(resolver.addresses("10.0.0.5", 443).await.is_err());
    let strict = PublicResolver::default();
    strict.ensure_addresses("example.com", &[public]).unwrap();
    for addresses in [&[][..], &[private], &[public, private]] {
        assert!(strict.ensure_addresses("example.com", addresses).is_err());
    }
    let literal = PublicResolver::new(&["[fd00::1]".into(), "10.0.0.5".into()]);
    assert_eq!(literal.addresses("10.0.0.5", 443).await.unwrap(), [private]);
    literal.addresses("[fd00::1]", 443).await.unwrap();
    assert!(literal.addresses("10.0.0.6", 443).await.is_err());
}

// A glob trusts private networks in its zone, but never loopback, link-local or this host.
#[test]
fn public_resolver_globs_never_reach_internal_addresses() {
    let resolver =
        PublicResolver::new(&["*.example.internal".into(), "db.example.internal".into()]);
    let own = nix::ifaddrs::getifaddrs()
        .unwrap()
        .filter_map(|interface| {
            Some(std::net::IpAddr::V4(
                interface.address?.as_sockaddr_in()?.ip(),
            ))
        })
        .find(|ip| !ip.is_loopback());
    let internal = ["127.0.0.1", "169.254.169.254", "fe80::1", "::1", "0.0.0.0"]
        .map(|ip| ip.parse().unwrap())
        .into_iter()
        .chain(own);
    for ip in internal {
        let address = [std::net::SocketAddr::new(ip, 443)];
        assert!(
            resolver
                .ensure_addresses("storage.example.internal", &address)
                .is_err(),
            "{ip}"
        );
        resolver
            .ensure_addresses("DB.example.internal.", &address)
            .unwrap();
    }
}

#[test]
fn host_addresses_include_loopback_and_mapped_forms_only() {
    assert!(is_host_address("127.0.0.1".parse().unwrap()));
    assert!(is_host_address("::ffff:127.0.0.1".parse().unwrap()));
    assert!(!is_host_address("192.0.2.1".parse().unwrap()));
}

#[test]
fn public_destinations_exclude_embedded_ipv4_transition_ranges() {
    for ip in ["2002:7f00:1::", "3fff::1", "::ffff:127.0.0.1", "100.64.0.1"] {
        assert!(!is_public_destination(ip.parse().unwrap()), "{ip}");
    }
    assert!(is_public_destination("2606:4700::1111".parse().unwrap()));
    assert!(is_public_destination("::ffff:8.8.8.8".parse().unwrap()));
}

mod routed;

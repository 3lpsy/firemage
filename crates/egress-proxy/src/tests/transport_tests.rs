use crate::{
    resolve::{self, Scope},
    transport::{self, Target},
};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::Instant,
};

#[tokio::test]
async fn approved_candidates_fall_back_without_resolving_again() {
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = origin.local_addr().unwrap();
    let closed = TcpListener::bind("[::1]:0").await.unwrap();
    let unavailable = closed.local_addr().unwrap();
    drop(closed);
    let target = Target::addresses(
        vec![unavailable, address],
        Instant::now() + Duration::from_secs(2),
    );
    let mut stream = transport::connect(&target, None, &firemage_outbound::NoSecrets)
        .await
        .unwrap();
    let (mut accepted, _) = origin.accept().await.unwrap();
    stream.write_all(b"ok").await.unwrap();
    let mut bytes = [0; 2];
    accepted.read_exact(&mut bytes).await.unwrap();
    assert_eq!(&bytes, b"ok");
    let expired = Target::addresses(vec![address], Instant::now() - Duration::from_millis(1));
    assert!(
        transport::connect(&expired, None, &firemage_outbound::NoSecrets)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn explicit_ipv6_cidrs_do_not_authorize_canonical_mapped_ipv4() {
    let deadline = Instant::now() + Duration::from_secs(2);
    assert!(
        resolve::destination(
            "::ffff:127.0.0.1",
            80,
            &["::/0".parse().unwrap()],
            Scope::Public,
            deadline
        )
        .await
        .is_err()
    );
    let approved = resolve::destination(
        "::ffff:127.0.0.1",
        80,
        &["::ffff:127.0.0.0/104".parse().unwrap()],
        Scope::Public,
        deadline,
    )
    .await
    .unwrap();
    assert_eq!(
        approved,
        vec!["127.0.0.1:80".parse::<std::net::SocketAddr>().unwrap()]
    );
    assert!(
        resolve::target(
            "fe80::1%lo",
            80,
            &["::/0".parse().unwrap()],
            Scope::Public,
            None
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn upstream_literals_use_socks_address_types_without_dns_or_cidr_overrides() {
    for host in ["8.8.8.8", "2001:4860:4860::8888", "::ffff:8.8.8.8"] {
        let address = host.parse::<std::net::IpAddr>().unwrap().to_canonical();
        let listener = TcpListener::bind("[::1]:0").await.unwrap();
        let proxy = firemage_egress_policy::UpstreamProxy {
            ca_secret: None,
            udp: None,
            delegated_dns_hosts: Default::default(),
            dns: firemage_egress_policy::DestinationDns::Proxy,
            url: format!("socks5://{}", listener.local_addr().unwrap()),
            username: None,
            password: None,
            ca_pem: None,
        };
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut greeting = [0; 3];
            stream.read_exact(&mut greeting).await.unwrap();
            assert_eq!(greeting, [5, 1, 0]);
            stream.write_all(&[5, 0]).await.unwrap();
            let mut header = [0; 4];
            stream.read_exact(&mut header).await.unwrap();
            let expected = match address {
                std::net::IpAddr::V4(address) => {
                    assert_eq!(header, [5, 1, 0, 1]);
                    address.octets().to_vec()
                }
                std::net::IpAddr::V6(address) => {
                    assert_eq!(header, [5, 1, 0, 4]);
                    address.octets().to_vec()
                }
            };
            let mut actual = vec![0; expected.len()];
            stream.read_exact(&mut actual).await.unwrap();
            assert_eq!(actual, expected);
            assert_eq!(stream.read_u16().await.unwrap(), 443);
            stream
                .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
                .await
                .unwrap();
            stream.write_all(b"address-type-ok").await.unwrap();
        });
        let target = resolve::target(host, 443, &[], Scope::Public, Some(&proxy))
            .await
            .unwrap();
        let mut stream = transport::connect(&target, Some(&proxy), &firemage_outbound::NoSecrets)
            .await
            .unwrap();
        let mut payload = Vec::new();
        stream.read_to_end(&mut payload).await.unwrap();
        assert_eq!(payload, b"address-type-ok");
        server.await.unwrap();
    }
}

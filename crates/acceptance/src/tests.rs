use crate::servers::{ConnectProxy, Listener, Origin, Reply, server_config};
use firemage_test_host::tls::{Authority, self_signed};
use std::{
    collections::BTreeSet,
    io::{Read, Write},
    net::{Ipv4Addr, TcpStream},
};

fn loopback() -> std::net::SocketAddr {
    (Ipv4Addr::LOCALHOST, 0).into()
}

// Exactly the argv a guest script uses: the installed name, then the probe's arguments.
fn probe(arguments: &[String]) -> bool {
    let argv = std::iter::once(crate::cases::PROBE.into())
        .chain(arguments.iter().map(Into::into))
        .collect();
    crate::dispatch(argv) == std::process::ExitCode::SUCCESS
}

fn strings(arguments: &[&str]) -> Vec<String> {
    arguments
        .iter()
        .map(|argument| (*argument).to_owned())
        .collect()
}

#[test]
fn the_probe_checks_status_body_and_reachability() {
    let origin = Origin::start(loopback(), None, |request| Reply {
        status: if request.path == "/ok" { 200 } else { 403 },
        body: b"fixture-body\n".to_vec(),
    })
    .unwrap();
    let url = |path: &str| format!("http://127.0.0.1:{}{path}", origin.port());
    assert!(probe(&strings(&[
        "http",
        "GET",
        &url("/ok"),
        "--direct",
        "--body",
        "fixture-body"
    ])));
    assert!(!probe(&strings(&[
        "http",
        "GET",
        &url("/ok"),
        "--direct",
        "--body",
        "other"
    ])));
    assert!(probe(&strings(&[
        "http",
        "POST",
        &url("/no"),
        "--direct",
        "--status",
        "403"
    ])));
    assert!(!probe(&strings(&[
        "http",
        "GET",
        &url("/ok"),
        "--direct",
        "--unreachable"
    ])));
    let closed = firemage_test_support::reserve_address(Ipv4Addr::LOCALHOST);
    let unused = format!("http://{closed}/");
    assert!(probe(&strings(&[
        "http",
        "GET",
        &unused,
        "--direct",
        "--unreachable"
    ])));
    assert_eq!(origin.requests().unwrap().len(), 4);
}

#[test]
fn the_tunnel_probe_requires_its_payload_back() {
    let echo = Listener::echo(loopback()).unwrap();
    assert!(probe(&strings(&["tunnel", &echo.address.to_string()])));
    let sink = Listener::spawn(loopback(), |_| {}).unwrap();
    assert!(!probe(&strings(&["tunnel", &sink.address.to_string()])));
}

#[test]
fn the_upstream_tunnels_only_authenticated_listed_targets() {
    let echo = Listener::echo(loopback()).unwrap();
    let target = echo.address.to_string();
    let proxy = ConnectProxy::start(
        loopback(),
        "user",
        "secret",
        BTreeSet::from([target.clone()]),
    )
    .unwrap();
    let connect = |authorization: &str, target: &str| {
        let mut stream = TcpStream::connect(("127.0.0.1", proxy.port())).unwrap();
        write!(
            stream,
            "CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{authorization}\r\n"
        )
        .unwrap();
        let mut reply = [0u8; 12];
        stream.read_exact(&mut reply).unwrap();
        (String::from_utf8_lossy(&reply).into_owned(), stream)
    };
    // base64("user:secret")
    let good = "Proxy-Authorization: Basic dXNlcjpzZWNyZXQ=\r\n";
    assert!(connect("", &target).0.ends_with("403"));
    assert!(connect(good, "127.0.0.1:9").0.ends_with("403"));
    let (status, mut stream) = connect(good, &target);
    assert!(status.ends_with("200"), "{status}");
    let mut rest = Vec::new();
    while !rest.ends_with(b"\r\n\r\n") {
        let mut byte = [0u8; 1];
        stream.read_exact(&mut byte).unwrap();
        rest.push(byte[0]);
    }
    stream.write_all(b"through").unwrap();
    let mut echoed = [0u8; 7];
    stream.read_exact(&mut echoed).unwrap();
    assert_eq!(&echoed, b"through");
    assert_eq!(proxy.seen().unwrap(), BTreeSet::from([target]));
}

#[test]
fn mtls_origins_record_client_certificates_and_refuse_strangers() {
    let authority = Authority::new("fixture CA").unwrap();
    let server = authority.issue(&["127.0.0.1"], false).unwrap();
    let client = authority.issue(&["fixture-client"], true).unwrap();
    let tls = server_config(&server, Some(&authority.certificate_der())).unwrap();
    let origin = Origin::start(loopback(), Some(tls), |_| Reply {
        status: 200,
        body: b"ok".to_vec(),
    })
    .unwrap();
    let url = format!("https://127.0.0.1:{}/", origin.port());
    let root = reqwest::Certificate::from_pem(authority.certificate_pem().as_bytes()).unwrap();
    let builder = || {
        reqwest::blocking::Client::builder()
            .add_root_certificate(root.clone())
            .no_proxy()
    };
    assert!(builder().build().unwrap().get(&url).send().is_err());
    let identity = format!("{}{}", client.certificate_pem, client.key_pem);
    let with_client = builder().identity(reqwest::Identity::from_pem(identity.as_bytes()).unwrap());
    let response = with_client.build().unwrap().get(&url).send().unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        origin
            .requests()
            .unwrap()
            .last()
            .unwrap()
            .client_certificates,
        1
    );
    let plain = self_signed(&["127.0.0.1"]).unwrap();
    assert!(server_config(&plain, None).is_ok());
}

#[test]
fn snapshot_ticks_follow_one_boot_token() {
    let console =
        "SNAPSHOT_TOKEN:abc\nSNAPSHOT_TICK:abc:1\nSNAPSHOT_TICK:abc:12\r\nSNAPSHOT_TICK:other:99\n";
    assert_eq!(crate::cases::highest_tick(console, "abc"), 12);
    assert_eq!(crate::cases::highest_tick(console, "missing"), 0);
}

#[test]
fn execution_order_starts_heaviest_cases_first() {
    let cases = strings(crate::cases::CASES);
    let ordered: Vec<&str> = crate::root::execution_order(&cases)
        .into_iter()
        .map(|index| cases[index].as_str())
        .collect();
    assert_eq!(
        ordered,
        [
            "network",
            "oci",
            "kernel-tests",
            "snapshots",
            "credentials",
            "mounts",
            "ssh",
            "services",
            "hardware",
            "shell",
            "lifecycle",
            "cli",
            "firecracker",
        ]
    );
}

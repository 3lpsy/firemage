use firemage_cli_support::backend::Backend;
use firemage_wire::{NetworkEventFilter, NetworkProtocol};
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::Duration,
};

#[tokio::test]
async fn remote_events_and_exports_send_protocol_filter() {
    for (protocol, expected) in [
        (NetworkProtocol::Http, "http"),
        (NetworkProtocol::WebSocket, "websocket"),
    ] {
        for export in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                    assert!(request.len() < 8192);
                }
                let request = String::from_utf8(request).unwrap();
                let target = request
                    .lines()
                    .next()
                    .unwrap()
                    .split_whitespace()
                    .nth(1)
                    .unwrap();
                let url = reqwest::Url::parse(&format!("http://localhost{target}")).unwrap();
                assert_eq!(
                    url.path(),
                    if export {
                        "/v1/vms/test/network/export"
                    } else {
                        "/v1/vms/test/network"
                    }
                );
                assert!(
                    url.query_pairs()
                        .any(|(key, value)| key == "protocol" && value == expected)
                );
                assert!(
                    url.query_pairs()
                        .any(|(key, value)| key == "q" && value == "a&b /?")
                );
                let body = if export {
                    ""
                } else {
                    r#"{"events":[],"next_before":null,"total":0}"#
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            });
            let backend = Backend::Remote(
                firemage_client::Client::new(&format!("http://{address}"), None, None).unwrap(),
            );
            let filter = NetworkEventFilter {
                protocol: Some(protocol),
                q: Some("a&b /?".into()),
                ..Default::default()
            };
            if export {
                backend.network_export("test", filter).await.unwrap();
            } else {
                backend.network_events("test", &filter).await.unwrap();
            }
            server.join().unwrap();
        }
    }
}

#[tokio::test]
async fn remote_pcap_download_streams_to_private_file_and_preserves_existing_output() {
    use std::os::unix::fs::PermissionsExt;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let payload = vec![0xab; 3 * 1024 * 1024];
    let expected = payload.clone();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
            assert!(request.len() < 8192);
        }
        assert!(
            String::from_utf8(request)
                .unwrap()
                .starts_with("GET /v1/vms/test/network/pcap?run=run-id HTTP/1.1\r\n")
        );
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        )
        .unwrap();
        stream.write_all(&payload).unwrap();
    });
    let backend = Backend::Remote(
        firemage_client::Client::new(&format!("http://{address}"), None, None).unwrap(),
    );
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("capture.pcap");
    assert_eq!(
        backend
            .download_network_pcap("test", Some("run-id"), &output)
            .await
            .unwrap(),
        expected.len() as u64
    );
    server.join().unwrap();
    assert_eq!(std::fs::read(&output).unwrap(), expected);
    assert_eq!(
        std::fs::metadata(&output).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(
        backend
            .download_network_pcap("test", None, &output)
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&output).unwrap(), expected);
}

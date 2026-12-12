use std::{
    io::{Read, Write},
    net::TcpListener,
    time::Duration,
};

#[tokio::test]
async fn binary_download_checks_declared_and_streamed_limits() {
    for (response, should_succeed) in [
        (b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\n\x00\xffK".as_slice(), true),
        (b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\n1234".as_slice(), false),
        (b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n2\r\n12\r\n2\r\n34\r\n0\r\n\r\n".as_slice(), false),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut header = Vec::new();
            while !header.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                header.push(byte[0]);
                assert!(header.len() < 8192);
            }
            let header = String::from_utf8(header).unwrap().to_ascii_lowercase();
            assert!(header.starts_with("get /v1/assets/id/content http/1.1\r\n"));
            assert!(header.contains("authorization: bearer download-test-token\r\n"));
            stream.write_all(response).unwrap();
        });
        let client = firemage_client::Client::new(&format!("http://{address}"), None, Some("download-test-token".into())).unwrap();
        let result = client.get_bytes("/v1/assets/id/content", 3).await;
        if should_succeed {
            assert_eq!(result.unwrap(), [0, 0xff, b'K']);
        } else {
            assert!(result.unwrap_err().to_string().contains("exceeds 3 bytes"));
        }
        server.join().unwrap();
    }
}

// Large transfers stream between the socket and a file; a download over its limit leaves
// no partial file behind.
#[tokio::test]
async fn file_transfers_stream_and_clean_up_partial_downloads() {
    use axum::{Router, body::Bytes, extract::DefaultBodyLimit, routing::get};
    let payload: Vec<u8> = (0..3 * 1024 * 1024).map(|index| index as u8).collect();
    let served = payload.clone();
    let app = Router::new().route(
        "/blob",
        get(move || async move { served.clone() }).post(|body: Bytes| async move {
            axum::Json(serde_json::json!({ "size": body.len(), "sum": body.iter().map(|b| *b as u64).sum::<u64>() }))
        }),
    ).layer(DefaultBodyLimit::disable());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let client = firemage_client::Client::new(&base, None, None).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("blob");
    let size = client
        .download_to("/blob", &output, payload.len() as u64)
        .await
        .unwrap();
    assert_eq!(size, payload.len() as u64);
    assert_eq!(std::fs::read(&output).unwrap(), payload);
    let reply: serde_json::Value = client
        .post_file("/blob", &output, payload.len() as u64)
        .await
        .unwrap();
    assert_eq!(reply["size"], payload.len());
    assert_eq!(reply["sum"], payload.iter().map(|b| *b as u64).sum::<u64>());
    assert!(
        client
            .post_file::<serde_json::Value>("/blob", &output, 10)
            .await
            .is_err()
    );
    let small = directory.path().join("small");
    assert!(client.download_to("/blob", &small, 10).await.is_err());
    assert!(!small.exists());
}

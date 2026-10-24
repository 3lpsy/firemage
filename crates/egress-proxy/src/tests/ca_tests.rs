use super::Authority;
use tokio::{io::AsyncWriteExt, net::TcpListener, process::Command};

#[tokio::test]
async fn strict_python_tls_accepts_issued_dns_ipv4_and_ipv6_certificates_after_reload() {
    let directory = tempfile::tempdir().unwrap();
    let authority = Authority::load(directory.path()).unwrap();
    let fingerprint = authority.fingerprint();
    drop(authority);
    let authority = Authority::load(directory.path()).unwrap();
    assert_eq!(authority.fingerprint(), fingerprint);
    let ca = directory.path().join("client-ca.pem");
    std::fs::write(&ca, authority.pem()).unwrap();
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
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            Command::new("python3")
                .args([
                    "-c",
                    r#"
import socket, ssl, sys
context = ssl.create_default_context(cafile=sys.argv[1])
context.verify_flags |= ssl.VERIFY_X509_STRICT
with socket.create_connection((sys.argv[3], int(sys.argv[4])), timeout=5) as raw:
    with context.wrap_socket(raw, server_hostname=sys.argv[2]) as channel:
        with channel.makefile('rb') as stream:
            assert stream.read(8) == b'secured\n'
"#,
                ])
                .arg(&ca)
                .args([name, address, &port.to_string()])
                .kill_on_drop(true)
                .output(),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        server.await.unwrap().unwrap();
    }
}

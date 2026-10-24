use super::support::*;
use firemage_egress_policy::{UpstreamProxy, UpstreamRoute, ValueSource};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

pub async fn proxy(scheme: &str, target: u16) -> (UpstreamRoute, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (pem, acceptor) = tls_server();
    let is_tls = scheme == "https";
    let socks = scheme == "socks5";
    let task = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        if is_tls {
            tunnel(acceptor.accept(stream).await.unwrap(), target, socks).await;
        } else {
            tunnel(stream, target, socks).await;
        }
    });
    (
        UpstreamRoute::Inline {
            proxy: UpstreamProxy {
                ca_secret: None,
                udp: None,
                delegated_dns_hosts: Default::default(),
                dns: firemage_wire::DestinationDns::Server,
                url: format!("{scheme}://localhost:{port}"),
                username: Some(ValueSource::Literal("user".into())),
                password: Some(ValueSource::Secret {
                    secret: "proxy-password".into(),
                    prefix: String::new(),
                }),
                ca_pem: is_tls.then_some(pem),
            },
        },
        task,
    )
}
async fn tunnel<S: AsyncRead + AsyncWrite + Unpin>(mut stream: S, target: u16, socks: bool) {
    if socks {
        let mut greeting = [0; 3];
        stream.read_exact(&mut greeting).await.unwrap();
        assert_eq!(greeting, [5, 1, 2]);
        stream.write_all(&[5, 2]).await.unwrap();
        assert_eq!(stream.read_u8().await.unwrap(), 1);
        let length = stream.read_u8().await.unwrap();
        let mut username = vec![0; length as usize];
        stream.read_exact(&mut username).await.unwrap();
        assert_eq!(username, b"user");
        let length = stream.read_u8().await.unwrap();
        let mut password = vec![0; length as usize];
        stream.read_exact(&mut password).await.unwrap();
        assert_eq!(password, b"credential");
        stream.write_all(&[1, 0]).await.unwrap();
        let mut command = [0; 10];
        stream.read_exact(&mut command).await.unwrap();
        assert_eq!(&command[..8], &[5, 1, 0, 1, 127, 0, 0, 1]);
        assert_eq!(u16::from_be_bytes([command[8], command[9]]), target);
        stream
            .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
            .await
            .unwrap();
    } else {
        let request = headers(&mut stream).await;
        assert!(request.starts_with(&format!("CONNECT 127.0.0.1:{target} HTTP/1.1")));
        assert!(request.contains("dXNlcjpjcmVkZW50aWFs"));
        stream
            .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
            .await
            .unwrap();
    }
    let mut destination = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, target))
        .await
        .unwrap();
    let _ = tokio::io::copy_bidirectional(&mut stream, &mut destination).await;
}

use firemage_outbound::transport::Stream;
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
};
use tokio_rustls::{TlsAcceptor, rustls};

pub struct Task(pub tokio::task::JoinHandle<()>);
impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}
pub type Log = Arc<Mutex<Vec<String>>>;

pub async fn dns() -> (Task, Log) {
    let socket = UdpSocket::bind("127.0.0.1:53").await.unwrap();
    let log: Log = Arc::default();
    let seen = log.clone();
    let task = tokio::spawn(async move {
        let mut data = [0; 4096];
        loop {
            let (size, peer) = socket.recv_from(&mut data).await.unwrap();
            let mut cursor = 12;
            let mut labels = Vec::new();
            while data[cursor] != 0 {
                let length = data[cursor] as usize;
                labels.push(std::str::from_utf8(&data[cursor + 1..cursor + 1 + length]).unwrap());
                cursor += 1 + length;
            }
            let name = labels.join(".");
            seen.lock().unwrap().push(name.clone());
            cursor += 1;
            let kind = u16::from_be_bytes([data[cursor], data[cursor + 1]]);
            cursor += 4;
            assert!(cursor <= size);
            let known = matches!(name.as_str(), "origin.test" | "proxy.test");
            let answer = known && kind == 1;
            let mut reply = data[..cursor].to_vec();
            reply[2..12].copy_from_slice(&[
                0x81,
                if known { 0x80 } else { 0x83 },
                0,
                1,
                0,
                u8::from(answer),
                0,
                0,
                0,
                0,
            ]);
            if answer {
                reply.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 0, 0, 4, 127, 0, 0, 1]);
            }
            socket.send_to(&reply, peer).await.unwrap();
        }
    });
    (Task(task), log)
}

pub fn certificate() -> (String, TlsAcceptor) {
    let cert = rcgen::generate_simple_self_signed(vec![
        "origin.test".into(),
        "proxy.test".into(),
        "proxyonly.test".into(),
    ])
    .unwrap();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![cert.cert.der().clone()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der()).into(),
    )
    .unwrap();
    (cert.cert.pem(), TlsAcceptor::from(Arc::new(config)))
}

pub async fn headers(socket: &mut Stream) -> anyhow::Result<String> {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        bytes.push(socket.read_u8().await?);
        anyhow::ensure!(bytes.len() < 65536, "oversized fixture request");
    }
    Ok(String::from_utf8(bytes)?)
}

pub async fn origin(tls: TlsAcceptor) -> (Task, SocketAddr, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let log: Log = Arc::default();
    let seen = log.clone();
    let task = tokio::spawn(async move {
        let mut tasks = tokio::task::JoinSet::new();
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let tls = tls.clone();
            let seen = seen.clone();
            tasks.spawn(async move {
                let Ok(socket) = tls.accept(socket).await else {
                    return;
                };
                let sni = socket.get_ref().1.server_name().unwrap().to_owned();
                let mut socket: Stream = Box::new(socket);
                let Ok(request) = headers(&mut socket).await else {
                    return;
                };
                assert!(
                    request
                        .to_ascii_lowercase()
                        .contains(&format!("host: {sni}:"))
                );
                seen.lock().unwrap().push(request);
                let _ = socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (Task(task), address, log)
}

pub async fn proxy(scheme: &str, tls: TlsAcceptor) -> (Task, SocketAddr, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let log: Log = Arc::default();
    let seen = log.clone();
    let scheme = scheme.to_owned();
    let task = tokio::spawn(async move {
        let mut tasks = tokio::task::JoinSet::new();
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let tls = tls.clone();
            let seen = seen.clone();
            let scheme = scheme.clone();
            tasks.spawn(async move {
                let mut socket: Stream = if scheme == "https" {
                    match tls.accept(socket).await {
                        Ok(socket) => {
                            assert_eq!(socket.get_ref().1.server_name(), Some("proxy.test"));
                            Box::new(socket)
                        }
                        Err(_) => return,
                    }
                } else {
                    Box::new(socket)
                };
                let target = if scheme == "socks5" {
                    use firemage_socks_protocol::*;
                    assert!(read_greeting(&mut socket).await.unwrap().contains(&0));
                    socket.write_all(&[5, 0]).await.unwrap();
                    let request = read_request(&mut socket).await.unwrap();
                    assert_eq!(request.command, Command::Connect);
                    let target = match request.address {
                        Address::Ip(address) => format!("ip:{address}"),
                        Address::Domain { host, port } => format!("name:{host}:{port}"),
                    };
                    write_reply(
                        &mut socket,
                        &Reply {
                            code: 0,
                            bound: Address::Ip(address),
                        },
                    )
                    .await
                    .unwrap();
                    target
                } else {
                    let Ok(request) = headers(&mut socket).await else {
                        return;
                    };
                    let target = request.split_whitespace().nth(1).unwrap().to_owned();
                    socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                    target
                };
                seen.lock().unwrap().push(target.clone());
                let port: u16 = target.rsplit(':').next().unwrap().parse().unwrap();
                let mut destination = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
                    .await
                    .unwrap();
                let _ = tokio::io::copy_bidirectional(&mut socket, &mut destination).await;
            });
        }
    });
    (Task(task), address, log)
}

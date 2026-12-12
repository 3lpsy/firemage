//! A one-request-per-connection HTTP origin, plain or TLS, that records what it was sent.

use super::Listener;
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Mutex},
};

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    /// Certificates the TLS client presented; zero for plain HTTP.
    pub client_certificates: usize,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

type Handler = dyn Fn(&Request) -> Reply + Send + Sync;

pub struct Origin {
    pub listener: Listener,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Origin {
    /// Serves `handler` on `bind`; with `tls` every connection is a TLS server session.
    pub fn start(
        bind: SocketAddr,
        tls: Option<Arc<ServerConfig>>,
        handler: impl Fn(&Request) -> Reply + Send + Sync + 'static,
    ) -> anyhow::Result<Self> {
        Self::start_on(TcpListener::bind(bind)?, tls, handler)
    }

    /// As [`Origin::start`] on an already bound listener.
    pub fn start_on(
        listener: TcpListener,
        tls: Option<Arc<ServerConfig>>,
        handler: impl Fn(&Request) -> Reply + Send + Sync + 'static,
    ) -> anyhow::Result<Self> {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let handler: Arc<Handler> = Arc::new(handler);
        let recorded = requests.clone();
        let listener = Listener::spawn_on(listener, move |stream| {
            match &tls {
                None => serve(stream, 0, handler.as_ref(), &recorded),
                Some(config) => tls_serve(stream, config.clone(), handler.as_ref(), &recorded),
            };
        })?;
        Ok(Self { listener, requests })
    }

    pub fn port(&self) -> u16 {
        self.listener.port()
    }

    pub fn requests(&self) -> anyhow::Result<Vec<Request>> {
        self.requests
            .lock()
            .map(|requests| requests.clone())
            .map_err(|_| anyhow::anyhow!("origin request log is poisoned"))
    }
}

fn tls_serve(
    stream: TcpStream,
    config: Arc<ServerConfig>,
    handler: &Handler,
    recorded: &Mutex<Vec<Request>>,
) -> Option<()> {
    let mut connection = StreamOwned::new(ServerConnection::new(config).ok()?, stream);
    while connection.conn.is_handshaking() {
        connection.conn.complete_io(&mut connection.sock).ok()?;
    }
    let presented = connection.conn.peer_certificates().map_or(0, <[_]>::len);
    serve(connection, presented, handler, recorded)
}

fn serve(
    mut stream: impl Read + Write,
    presented: usize,
    handler: &Handler,
    recorded: &Mutex<Vec<Request>>,
) -> Option<()> {
    let head = read_head(&mut stream)?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split_whitespace();
    let request = Request {
        method: first.next()?.to_owned(),
        path: first.next()?.to_owned(),
        headers: lines
            .filter_map(|line| line.split_once(':'))
            .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
            .collect(),
        client_certificates: presented,
    };
    let reply = handler(&request);
    // Recorded before replying: a client holding the reply must find its request.
    recorded.lock().ok()?.push(request);
    let head = format!(
        "HTTP/1.1 {} Fixture\r\nContent-Length: {}\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n",
        reply.status,
        reply.body.len()
    );
    stream.write_all(head.as_bytes()).ok()?;
    stream.write_all(&reply.body).ok()?;
    stream.flush().ok()
}

/// Reads up to the blank line ending a request or response head (at most 64 KiB).
pub fn read_head(stream: &mut impl Read) -> Option<String> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 64 * 1024 || stream.read(&mut byte).ok()? == 0 {
            return None;
        }
        head.push(byte[0]);
    }
    String::from_utf8(head).ok()
}

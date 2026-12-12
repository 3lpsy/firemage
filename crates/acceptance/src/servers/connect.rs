//! An authenticating HTTP CONNECT upstream that only tunnels to listed targets and records each.

use super::{Listener, http::read_head};
use base64::Engine;
use std::{
    collections::BTreeSet,
    io::Write,
    net::{Shutdown, SocketAddr, TcpStream},
    sync::{Arc, Mutex},
    time::Duration,
};

pub struct ConnectProxy {
    pub listener: Listener,
    seen: Arc<Mutex<Vec<String>>>,
}

impl ConnectProxy {
    pub fn start(
        bind: SocketAddr,
        username: &str,
        password: &str,
        targets: BTreeSet<String>,
    ) -> anyhow::Result<Self> {
        let expected = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("{username}:{password}"))
        );
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = seen.clone();
        let listener = Listener::spawn(bind, move |mut client| {
            let Some(head) = read_head(&mut client) else {
                return;
            };
            let target = head
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_owned();
            let authorized = head
                .split("\r\n")
                .filter_map(|line| line.split_once(':'))
                .any(|(key, value)| {
                    key.trim().eq_ignore_ascii_case("proxy-authorization")
                        && value.trim() == expected
                });
            if !head.starts_with("CONNECT ") || !authorized || !targets.contains(&target) {
                let _ = client.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
                return;
            }
            let Ok(upstream) = target
                .parse::<SocketAddr>()
                .map_err(|_| ())
                .and_then(|address| {
                    TcpStream::connect_timeout(&address, Duration::from_secs(5)).map_err(|_| ())
                })
            else {
                let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n");
                return;
            };
            {
                let Ok(mut seen) = recorded.lock() else {
                    return;
                };
                seen.push(target);
            }
            if client
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .is_ok()
            {
                relay(client, upstream);
            }
        })?;
        Ok(Self { listener, seen })
    }

    pub fn port(&self) -> u16 {
        self.listener.port()
    }

    /// Every target tunnelled so far, once each.
    pub fn seen(&self) -> anyhow::Result<BTreeSet<String>> {
        Ok(self
            .seen
            .lock()
            .map_err(|_| anyhow::anyhow!("proxy request log is poisoned"))?
            .iter()
            .cloned()
            .collect())
    }
}

fn relay(client: TcpStream, upstream: TcpStream) {
    let pump = |mut from: TcpStream, mut to: TcpStream| {
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut from, &mut to);
            let _ = to.shutdown(Shutdown::Write);
        })
    };
    let (Ok(client_reader), Ok(upstream_reader)) = (client.try_clone(), upstream.try_clone())
    else {
        return;
    };
    let outbound = pump(client_reader, upstream);
    let inbound = pump(upstream_reader, client);
    let _ = outbound.join();
    let _ = inbound.join();
}

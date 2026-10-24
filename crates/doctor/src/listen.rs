use crate::Check;
use firemage_config::{Listener, Server};
use std::{
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::Path,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

const TIMEOUT: Duration = Duration::from_secs(2);

/// Where `serve` would listen: a Unix socket's directory rules, or a TCP probe that connects
/// first and binds only when nothing answers. Direct mode has no listener.
pub(crate) async fn check(config: &Server, is_direct: bool) -> Check {
    if is_direct {
        return Check::skip("listen", "direct mode has no listener");
    }
    match config.ensure_listener() {
        Err(error) => Check::fail("listen", format!("{error:#}")),
        Ok(Listener::Unix(path)) => unix(&path),
        Ok(Listener::Tcp { address, is_tls }) => tcp(address, is_tls).await,
    }
}

/// A missing directory may still come from systemd's `RuntimeDirectory=` at service start.
fn unix(path: &Path) -> Check {
    const FIX: &str =
        "create the socket directory owned by the service user and not group/world writable";
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.exists() {
        return Check::warn(
            "listen",
            format!(
                "{} does not exist yet; serve needs it at start",
                parent.display()
            ),
        )
        .with_fix(FIX);
    }
    match firemage_config::ensure_socket_directory(path) {
        Ok(directory) => Check::ok(
            "listen",
            format!("{} is ready for the socket", directory.display()),
        ),
        Err(error) => Check::fail("listen", format!("{}: {error:#}", path.display())).with_fix(FIX),
    }
}

pub(crate) async fn tcp(address: SocketAddr, is_tls: bool) -> Check {
    let target = SocketAddr::new(reachable(address.ip()), address.port());
    let stream = tokio::time::timeout(TIMEOUT, TcpStream::connect(target)).await;
    let Ok(Ok(mut stream)) = stream else {
        return bind(address);
    };
    if is_tls {
        return Check::ok(
            "listen",
            format!("{address} accepts connections; TLS listeners are not identified"),
        );
    }
    if is_firemage(&mut stream, address).await {
        Check::ok("listen", format!("Firemage already answers on {address}"))
    } else {
        Check::warn(
            "listen",
            format!("another service listens on {address}; serve cannot bind it"),
        )
        .with_fix("stop that service or choose another listen address")
    }
}

/// Nothing answered: binding briefly tells a free address from one serve cannot use.
fn bind(address: SocketAddr) -> Check {
    match std::net::TcpListener::bind(address) {
        Ok(listener) => {
            drop(listener);
            Check::ok("listen", format!("{address} is free"))
        }
        Err(error) if error.kind() == ErrorKind::AddrInUse => Check::warn(
            "listen",
            format!("{address} is in use but refused a connection"),
        )
        .with_fix("stop the other listener or choose another listen address"),
        Err(error) => Check::fail("listen", format!("cannot bind {address}: {error}")).with_fix(
            "use an address of this host; ports below 1024 need root or CAP_NET_BIND_SERVICE",
        ),
    }
}

/// A wildcard listener is reached through loopback of the same family.
fn reachable(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        IpAddr::V6(ip) if ip.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        ip => ip,
    }
}

/// Asks `/health` without credentials and reads at most 4 KiB of the answer.
async fn is_firemage(stream: &mut TcpStream, address: SocketAddr) -> bool {
    let request = format!("GET /health HTTP/1.0\r\nHost: {address}\r\n\r\n");
    let exchange = async move {
        stream.write_all(request.as_bytes()).await?;
        let mut response = Vec::new();
        stream.take(4096).read_to_end(&mut response).await?;
        Ok::<_, std::io::Error>(response)
    };
    match tokio::time::timeout(TIMEOUT, exchange).await {
        Ok(Ok(response)) => is_health(&response),
        _ => false,
    }
}

/// Firemage answers `GET /health` with 200 and `{"status":"ok"}`.
pub(crate) fn is_health(response: &[u8]) -> bool {
    let response = String::from_utf8_lossy(response);
    let Some((head, body)) = response.split_once("\r\n\r\n") else {
        return false;
    };
    let status = head.lines().next().unwrap_or("");
    status.starts_with("HTTP/1.")
        && status.split_whitespace().nth(1) == Some("200")
        && body.trim() == r#"{"status":"ok"}"#
}

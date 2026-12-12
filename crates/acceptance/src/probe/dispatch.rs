//! Probe command dispatch, HTTP/tunnel checks, and simple TCP/UDP echo listeners.

use reqwest::blocking::Client;
use std::{
    io::{Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket},
    process::ExitCode,
    time::Duration,
};

const TUNNEL_PAYLOAD: &[u8] = b"\x00\xffbinary-tunnel\x01";

pub fn run(arguments: &[String]) -> ExitCode {
    let result = match arguments.split_first() {
        Some((command, rest)) if command == "http" => http(rest),
        Some((command, [address])) if command == "tunnel" => tunnel(address),
        Some((command, [address])) if command == "listen-tcp" => listen_tcp(address),
        Some((command, [address])) if command == "listen-udp" => listen_udp(address),
        Some((command, rest)) if command == "socks5-tcp" => super::socks::tcp(rest),
        Some((command, rest)) if command == "socks5-udp" => super::socks::udp(rest),
        Some((command, rest)) if command == "ssh-agent" => super::ssh_agent::run(rest),
        _ => Err(
            "usage: fm-probe http|tunnel|listen-tcp|listen-udp|socks5-tcp|socks5-udp|ssh-agent ..."
                .into(),
        ),
    };
    match result {
        Ok(summary) => {
            println!("probe ok: {summary}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("probe failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn http(arguments: &[String]) -> Result<String, String> {
    let [method, url, options @ ..] = arguments else {
        return Err("http needs METHOD URL".into());
    };
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10));
    // Guests get Firemage's interception CA through the variable curl reads.
    if let Ok(bundle) = std::env::var("CURL_CA_BUNDLE").map(std::fs::read) {
        let bundle = bundle.map_err(|error| format!("CURL_CA_BUNDLE: {error}"))?;
        for certificate in reqwest::Certificate::from_pem_bundle(&bundle).map_err(text)? {
            builder = builder.add_root_certificate(certificate);
        }
    }
    let (mut headers, mut status, mut body, mut unreachable) = (Vec::new(), 200u16, None, false);
    let mut options = options.iter();
    while let Some(option) = options.next() {
        let mut value = || {
            options
                .next()
                .cloned()
                .ok_or(format!("{option} needs a value"))
        };
        match option.as_str() {
            "--header" => headers.push(value()?),
            "--direct" => builder = builder.no_proxy(),
            "--proxy" => builder = builder.proxy(reqwest::Proxy::all(value()?).map_err(text)?),
            "--insecure" => builder = builder.danger_accept_invalid_certs(true),
            "--status" => status = value()?.parse().map_err(text)?,
            "--body" => body = Some(value()?),
            "--unreachable" => unreachable = true,
            other => return Err(format!("unknown option {other}")),
        }
    }
    let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(text)?;
    let mut request = builder.build().map_err(text)?.request(method.clone(), url);
    for header in &headers {
        let (name, value) = header.split_once(':').ok_or("headers are NAME: VALUE")?;
        request = request.header(name.trim(), value.trim());
    }
    match (request.send(), unreachable) {
        (Err(_), true) => Ok(format!("{method} {url} unreachable")),
        (Ok(response), true) => Err(format!("{method} {url} answered {}", response.status())),
        (Err(error), false) => Err(format!("{method} {url}: {error:?}")),
        (Ok(response), false) => {
            let actual = response.status().as_u16();
            let text = response.text().map_err(text)?;
            if actual != status {
                return Err(format!(
                    "{method} {url}: {actual}, expected {status}: {text}"
                ));
            }
            if body.as_deref().is_some_and(|body| body != text.trim()) {
                return Err(format!("{method} {url}: body {text:?}"));
            }
            Ok(format!("{method} {url} {actual}"))
        }
    }
}

// Writes a binary payload through a tunnel to an echo and requires the same bytes back.
fn tunnel(address: &str) -> Result<String, String> {
    let address: SocketAddr = address.parse().map_err(text)?;
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(5)).map_err(text)?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(text)?;
    stream.write_all(TUNNEL_PAYLOAD).map_err(text)?;
    stream.shutdown(Shutdown::Write).map_err(text)?;
    let mut echoed = Vec::new();
    stream.take(4096).read_to_end(&mut echoed).map_err(text)?;
    if echoed != TUNNEL_PAYLOAD {
        return Err(format!("tunnel returned {echoed:?}"));
    }
    Ok(format!("tunnel {address} echoed {} bytes", echoed.len()))
}

// Serves a TCP echo loop on `address` for inbound service-map and isolation checks.
fn listen_tcp(address: &str) -> Result<String, String> {
    let listener = TcpListener::bind(address).map_err(text)?;
    for incoming in listener.incoming() {
        let Ok(stream) = incoming else { continue };
        std::thread::spawn(move || {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
            if let Ok(mut reader) = stream.try_clone() {
                let mut writer = stream;
                let _ = std::io::copy(&mut reader, &mut writer);
            }
        });
    }
    Ok(format!("tcp listener {address} stopped"))
}

// Serves a UDP echo loop on `address` for inbound UDP service-map checks.
fn listen_udp(address: &str) -> Result<String, String> {
    let socket = UdpSocket::bind(address).map_err(text)?;
    let mut buffer = [0u8; 2048];
    loop {
        let Ok((length, peer)) = socket.recv_from(&mut buffer) else {
            continue;
        };
        let _ = socket.send_to(&buffer[..length], peer);
    }
}

pub(super) fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

use super::{Stream, Target};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(crate) async fn http_connect(
    stream: &mut Stream,
    target: &Target,
    credentials: Option<(String, String)>,
) -> Result<()> {
    let mut request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some((username, password)) = credentials {
        ensure!(
            !username.contains(':'),
            "HTTP proxy username cannot contain colon"
        );
        request.push_str(&format!(
            "Proxy-Authorization: Basic {}\r\n",
            STANDARD.encode(format!("{username}:{password}"))
        ));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut response = Vec::new();
    while !response.ends_with(b"\r\n\r\n") {
        ensure!(
            response.len() < 16384,
            "upstream proxy response headers too large"
        );
        response.push(stream.read_u8().await?);
    }
    let response = std::str::from_utf8(&response)?;
    let status = response
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>();
    ensure!(
        status.len() >= 2 && matches!(status[0], "HTTP/1.1" | "HTTP/1.0"),
        "upstream proxy denied CONNECT"
    );
    // Keep only a well-formed status number; the reason phrase and headers are proxy text.
    let code = Some(status[1])
        .filter(|code| code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|code| code.parse::<u16>().ok());
    match code {
        Some(200) => Ok(()),
        Some(code @ 100..=599) => Err(crate::OutboundFailure::ProxyStatus(code).into()),
        _ => anyhow::bail!("upstream proxy denied CONNECT"),
    }
}

pub(crate) async fn socks5(
    stream: &mut Stream,
    target: &Target,
    credentials: Option<(String, String)>,
) -> Result<()> {
    use firemage_socks_protocol::{Address, Command, client_handshake};
    let address = match target {
        Target::Address(address) => Address::Ip(*address),
        Target::Name(host, port) => Address::Domain {
            host: host.clone(),
            port: *port,
        },
    };
    client_handshake(
        stream,
        Command::Connect,
        &address,
        credentials
            .as_ref()
            .map(|(user, password)| (user.as_str(), password.as_str())),
    )
    .await?;
    Ok(())
}

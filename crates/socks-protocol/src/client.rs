use crate::{Address, Command, Request, read_reply};
use anyhow::{Result, ensure};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Negotiates exactly the configured authentication method, then returns the proxy's bound address.
pub async fn client_handshake(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin + ?Sized),
    command: Command,
    address: &Address,
    credentials: Option<(&str, &str)>,
) -> Result<Address> {
    ensure!(
        matches!(command, Command::Connect | Command::UdpAssociate),
        "unsupported upstream SOCKS5 command"
    );
    ensure!(
        command != Command::Connect || address.port() != 0,
        "SOCKS5 CONNECT requires a destination port"
    );
    let request = Request {
        command,
        address: address.clone(),
    }
    .encode()?;
    if let Some((user, password)) = credentials {
        ensure!(
            !user.is_empty() && user.len() <= 255 && !password.is_empty() && password.len() <= 255,
            "SOCKS5 credentials must be 1-255 bytes"
        );
    }
    let method = if credentials.is_some() { 2 } else { 0 };
    stream.write_all(&[5, 1, method]).await?;
    let mut selected = [0; 2];
    stream.read_exact(&mut selected).await?;
    ensure!(
        selected == [5, method],
        "SOCKS5 authentication method rejected"
    );
    if let Some((user, password)) = credentials {
        let mut auth = vec![1, user.len() as u8];
        auth.extend(user.as_bytes());
        auth.push(password.len() as u8);
        auth.extend(password.as_bytes());
        stream.write_all(&auth).await?;
        stream.read_exact(&mut selected).await?;
        ensure!(selected == [1, 0], "SOCKS5 authentication failed");
    }
    stream.write_all(&request).await?;
    let reply = read_reply(stream).await?;
    ensure!(
        reply.code == 0,
        "SOCKS5 request rejected with code {}",
        reply.code
    );
    Ok(reply.bound)
}

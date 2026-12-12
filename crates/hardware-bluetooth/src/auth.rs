use anyhow::{Result, ensure};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

/// Relay only anonymous authentication to the private bus, never the frontend's EXTERNAL identity.
pub async fn authenticate(
    guest: &mut (impl AsyncBufRead + AsyncWrite + Unpin),
    private: &mut (impl AsyncBufRead + AsyncWrite + Unpin),
) -> Result<()> {
    tokio::time::timeout(std::time::Duration::from_secs(5), handshake(guest, private)).await??;
    Ok(())
}
async fn handshake(
    guest: &mut (impl AsyncBufRead + AsyncWrite + Unpin),
    private: &mut (impl AsyncBufRead + AsyncWrite + Unpin),
) -> Result<()> {
    let mut total = 0;
    let mut first = true;
    let mut authenticated = false;
    loop {
        let mut line = line(guest, &mut total).await?;
        if first {
            ensure!(
                line.first() == Some(&0),
                "missing D-Bus authentication prefix"
            );
            line.remove(0);
            private.write_all(&[0]).await?;
            first = false;
        }
        match line.as_slice() {
            b"AUTH\r\n" => guest.write_all(b"REJECTED ANONYMOUS\r\n").await?,
            b"BEGIN\r\n" if authenticated => {
                private.write_all(&line).await?;
                private.flush().await?;
                return Ok(());
            }
            b"NEGOTIATE_UNIX_FD\r\n" => {
                guest
                    .write_all(b"ERROR Unix file descriptors are unavailable\r\n")
                    .await?
            }
            b"CANCEL\r\n" => {
                private.write_all(&line).await?;
                private.flush().await?;
                let _ = self::line(private, &mut total).await?;
                authenticated = false;
                guest.write_all(b"REJECTED ANONYMOUS\r\n").await?;
            }
            _ if !authenticated
                && (line == b"AUTH ANONYMOUS\r\n" || line.starts_with(b"AUTH ANONYMOUS ")) =>
            {
                if let Some(value) = line.strip_prefix(b"AUTH ANONYMOUS ") {
                    let trace = &value[..value.len() - 2];
                    ensure!(
                        trace.len().is_multiple_of(2) && trace.iter().all(u8::is_ascii_hexdigit),
                        "invalid anonymous trace"
                    );
                }
                private.write_all(b"AUTH ANONYMOUS\r\n").await?;
                private.flush().await?;
                let reply = self::line(private, &mut total).await?;
                ensure!(
                    reply.starts_with(b"OK ")
                        && reply.len() == 37
                        && reply[3..35].iter().all(u8::is_ascii_hexdigit),
                    "private bus authentication failed"
                );
                guest.write_all(&reply).await?;
                authenticated = true;
            }
            _ if !authenticated && line.starts_with(b"AUTH ") => {
                let mut offer = line[5..line.len() - 2].splitn(2, |byte| *byte == b' ');
                let mechanism = offer.next().unwrap_or_default();
                let trace = offer.next().unwrap_or_default();
                ensure!(
                    !mechanism.is_empty()
                        && mechanism
                            .iter()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(byte))
                        && trace.len().is_multiple_of(2)
                        && trace.iter().all(u8::is_ascii_hexdigit),
                    "invalid D-Bus authentication offer"
                );
                guest.write_all(b"REJECTED ANONYMOUS\r\n").await?;
            }
            _ => anyhow::bail!("unsupported D-Bus authentication mechanism"),
        }
        guest.flush().await?;
    }
}
async fn line(reader: &mut (impl AsyncBufRead + Unpin), total: &mut usize) -> Result<Vec<u8>> {
    let mut line = Vec::new();
    loop {
        let bytes = reader.fill_buf().await?;
        ensure!(!bytes.is_empty(), "D-Bus authentication ended");
        let length = bytes
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(bytes.len(), |position| position + 1);
        ensure!(
            line.len() + length <= 4096 && *total + length <= 16384,
            "D-Bus authentication limit exceeded"
        );
        line.extend_from_slice(&bytes[..length]);
        reader.consume(length);
        *total += length;
        if line.last() == Some(&b'\n') {
            ensure!(line.ends_with(b"\r\n"), "invalid D-Bus authentication line");
            return Ok(line);
        }
    }
}

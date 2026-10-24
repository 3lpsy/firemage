//! A bounded SSH key exchange probe. It never authenticates or opens a channel.
mod algorithms;
mod cipher;
mod curve;
mod dh;
mod exchange;
mod extensions;
mod framing;
mod host;
mod negotiation;
mod wire;

use anyhow::{Result, anyhow, ensure};
use framing::{CLIENT_ID, Transport};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite};

#[derive(Default)]
pub struct Options {
    /// Advertise host certificate algorithms when the caller has a CA policy.
    pub certificates: bool,
    /// Wait up to one second for authenticated SSH extension information.
    pub extensions: bool,
}
#[derive(Debug)]
pub struct Observation {
    pub public_key: ssh_key::PublicKey,
    pub host_bound: Option<bool>,
}

/// The callback runs after the host proves possession of its key, before NEWKEYS.
/// It must validate the supplied raw key or certificate against the endpoint policy.
pub async fn probe<S, F>(stream: S, options: Options, verify_host: F) -> Result<Observation>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnOnce(&[u8]) -> Result<()>,
{
    let mut transport = Transport::new(stream);
    let (public_key, mut opening) = tokio::time::timeout(Duration::from_secs(10), async {
        let remote_id = transport.identify().await?;
        let local = negotiation::proposal(options.certificates)?;
        transport.send_plain(&local).await?;
        let remote = transport.expect(20).await?;
        let selected = negotiation::negotiate(&remote, options.certificates)?;
        transport.strict = selected.strict;
        ensure!(
            !selected.strict || transport.sequence == 1,
            "SSH strict key exchange was not the first server packet"
        );
        if selected.skip_guess {
            transport.read_plain().await?;
        }
        let mut transcript = Vec::new();
        for value in [CLIENT_ID, &remote_id, &local, &remote] {
            wire::string(&mut transcript, value);
        }
        let exchange = exchange::exchange(&mut transport, selected.kex, transcript).await?;
        let public = host::verify(
            selected.host,
            &exchange.host,
            &exchange.signature,
            &exchange.hash,
        )?;
        verify_host(&exchange.host)?;
        let opening = cipher::Opening::new(selected.cipher_in, selected.mac_in, &exchange)?;
        transport.send_plain(&[21]).await?;
        ensure!(
            transport.expect(21).await? == [21],
            "invalid SSH NEWKEYS message"
        );
        if selected.strict {
            transport.sequence = 0;
        }
        Ok::<_, anyhow::Error>((public, opening))
    })
    .await
    .map_err(|_| anyhow!("SSH host key verification timed out"))??;
    let host_bound = if options.extensions {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        loop {
            match tokio::time::timeout_at(deadline, transport.io.fill_buf()).await {
                Err(_) => break None,
                Ok(available) => ensure!(
                    !available?.is_empty(),
                    "SSH server closed while waiting for extensions"
                ),
            }
            let packet = tokio::time::timeout_at(
                deadline,
                opening.read(&mut transport.io, transport.sequence),
            )
            .await
            .map_err(|_| anyhow!("SSH extension packet was incomplete at its deadline"))??;
            transport.advance()?;
            if packet[0] == 7 {
                break Some(extensions::host_bound(&packet)?);
            }
            ensure!(
                framing::is_noise(&packet)?,
                "unexpected SSH message while waiting for extensions"
            );
        }
    } else {
        None
    };
    Ok(Observation {
        public_key,
        host_bound,
    })
}

#[cfg(test)]
mod tests;

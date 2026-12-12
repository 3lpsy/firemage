use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncWrite};

/// Completes a signed key exchange without authenticating a user or opening a channel.
pub async fn probe_host_key<S>(stream: S) -> anyhow::Result<String>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    probe(stream, None, false).await.map(|(key, _)| key)
}

/// Checks a live server against its exact host key or certificate authority policy.
pub async fn probe_trusted_host<S>(
    stream: S,
    policy: firemage_identity_ssh::Policy,
) -> anyhow::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    probe(stream, Some(policy), false).await.map(|_| ())
}

/// Reports typed host-bound negotiation without submitting any authentication request.
pub async fn probe_host_capability<S>(
    stream: S,
    policy: firemage_identity_ssh::Policy,
) -> anyhow::Result<Option<bool>>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    probe(stream, Some(policy), true)
        .await
        .map(|(_, capability)| capability)
}

async fn probe<S>(
    stream: S,
    policy: Option<firemage_identity_ssh::Policy>,
    wait_capability: bool,
) -> anyhow::Result<(String, Option<bool>)>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    static PROBES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
    let _permit = PROBES
        .try_acquire()
        .map_err(|_| firemage_errors::unavailable!("SSH server checks are busy; retry shortly"))?;
    let options = firemage_ssh_probe::Options {
        certificates: policy
            .as_ref()
            .is_some_and(|p| p.hosts.iter().any(|h| h.is_ca)),
        extensions: wait_capability,
    };
    let observation = firemage_ssh_probe::probe(stream, options, |blob| {
        if let Some(policy) = &policy {
            let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?;
            policy.ensure_host(blob, now)?;
        } else {
            // Automatic enrollment advertises raw host keys only.
            ssh_key::PublicKey::from_bytes(blob)?;
        }
        Ok(())
    })
    .await?;
    let text = observation.public_key.to_openssh()?;
    if text.len() > 16384 {
        return Err(firemage_errors::upstream!(
            "SSH host key exceeds its size limit"
        ));
    }
    Ok((text, observation.host_bound))
}

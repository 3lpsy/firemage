pub(crate) use firemage_outbound::transport::tls;
pub use firemage_outbound::transport::validate_ca_pem;
use firemage_outbound::transport::{Stream, Target as DialTarget};
use std::{net::SocketAddr, time::Duration};
use tokio::time::Instant;

pub(crate) struct Target {
    candidates: Vec<DialTarget>,
    deadline: Instant,
}
impl Target {
    pub(crate) fn candidates(&self) -> &[DialTarget] {
        &self.candidates
    }
    pub(crate) fn name(host: String, port: u16, deadline: Instant) -> Self {
        Self {
            candidates: vec![DialTarget::Name(host, port)],
            deadline,
        }
    }
    pub(crate) fn addresses(addresses: Vec<SocketAddr>, deadline: Instant) -> Self {
        Self {
            candidates: addresses.into_iter().map(DialTarget::Address).collect(),
            deadline,
        }
    }
}

/// Resolve once, then try only approved addresses within one connection-setup deadline.
pub(crate) async fn connect(
    target: &Target,
    upstream: Option<&firemage_egress_policy::UpstreamProxy>,
    secrets: &dyn firemage_request_signing::SecretResolver,
) -> anyhow::Result<Stream> {
    anyhow::ensure!(
        !target.candidates.is_empty(),
        "destination has no approved addresses"
    );
    let mut last = None;
    for (index, candidate) in target.candidates.iter().enumerate() {
        let remaining = target.deadline.saturating_duration_since(Instant::now());
        anyhow::ensure!(
            !remaining.is_zero(),
            "destination connection setup timed out"
        );
        let budget = if index + 1 < target.candidates.len() {
            remaining.min(Duration::from_secs(2))
        } else {
            remaining
        };
        match tokio::time::timeout(
            budget,
            firemage_outbound::transport::connect(candidate, upstream, secrets),
        )
        .await
        {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(error)) if firemage_outbound::is_unavailable(&error) => last = Some(error),
            Ok(Err(error)) => return Err(error),
            Err(_) => last = Some(anyhow::anyhow!("destination connection timed out")),
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("destination connection failed")))
}

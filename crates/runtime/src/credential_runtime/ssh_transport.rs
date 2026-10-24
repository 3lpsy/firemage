use firemage_wire::{EgressPolicy, TrustConfiguration};
use std::net::{IpAddr, SocketAddr};

pub(super) fn host_alias(host: &str) -> String {
    firemage_network_types::canonical_host(host.trim_matches(['[', ']']))
}

pub(super) fn endpoint(
    policy: Option<&EgressPolicy>,
    trust: &TrustConfiguration,
    gateway: IpAddr,
    expected_proxy: Option<&firemage_egress_policy::UpstreamProxy>,
) -> anyhow::Result<SocketAddr> {
    let TrustConfiguration::Ssh { host, port, .. } = trust else {
        anyhow::bail!("SSH server trust required");
    };
    let wanted = host_alias(host);
    let tunnel = policy.into_iter().flat_map(|policy| &policy.tunnels).filter(|tunnel| {
        tunnel.upstream.as_ref().and_then(|route| route.resolved_proxy().ok()).is_some_and(|proxy| proxy == expected_proxy)
            && matches!(&tunnel.destination, firemage_egress_policy::TunnelDestination::Tcp { host, port: destination_port }
            if *destination_port == *port && host_alias(host) == wanted)
    }).min_by_key(|tunnel| tunnel.listen_port);
    let tunnel = tunnel.ok_or_else(|| anyhow::anyhow!("Add a TCP tunnel to {host}:{port} in this VM's egress policy using the same upstream route as its server trust."))?;
    Ok(SocketAddr::new(gateway, tunnel.listen_port))
}

pub(super) fn known_hosts(trust: &TrustConfiguration, public: &str) -> anyhow::Result<String> {
    let TrustConfiguration::Ssh { host, .. } = trust else {
        anyhow::bail!("SSH server trust required");
    };
    let parsed = firemage_identity_trust::validate_trust(trust, public.as_bytes())?;
    let host = host_alias(host);
    parsed
        .ssh_keys
        .into_iter()
        .map(|key| {
            let public = ssh_key::PublicKey::from_bytes(&key.key)?.to_openssh()?;
            Ok(format!(
                "{}{host} {public}\n",
                if key.is_ca { "@cert-authority " } else { "" }
            ))
        })
        .collect()
}

#[cfg(test)]
#[path = "ssh_transport/tests.rs"]
mod tests;

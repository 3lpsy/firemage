use anyhow::{Result, ensure};
use firemage_egress_policy::{
    Decision, EgressPolicy, RuleAction, SocksDestination, SocksTransport, decide_socks,
};
use firemage_socks_protocol::Address;

pub(super) fn host(address: &Address) -> (String, u16) {
    match address {
        Address::Ip(address) => (address.ip().to_canonical().to_string(), address.port()),
        Address::Domain { host, port } => (firemage_network_types::canonical_host(host), *port),
    }
}

pub(super) fn decision(
    policy: &EgressPolicy,
    transport: SocksTransport,
    address: &Address,
) -> Decision {
    let (host, port) = host(address);
    if port == 0 {
        Decision::Deny(None)
    } else {
        decide_socks(&policy.socks, transport, &host, port)
    }
}

pub(super) async fn target(
    policy: &EgressPolicy,
    index: usize,
    address: &Address,
) -> Result<crate::transport::Target> {
    let (host, port) = host(address);
    let rule = &policy.socks[index];
    let proxy = rule
        .upstream
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("unresolved SOCKS route"))?
        .resolved_proxy()?;
    let allowed = match &rule.destination {
        SocksDestination::Network { cidr } if rule.allowed_ips.is_empty() => vec![*cidr],
        _ => rule.allowed_ips.clone(),
    };
    let target =
        crate::resolve::target(&host, port, &allowed, crate::resolve::Scope::Public, proxy).await?;
    for deny in policy.socks.iter().filter(|rule| {
        rule.action == RuleAction::Deny
            && matches!(rule.destination, SocksDestination::Network { .. })
    }) {
        for candidate in target.candidates() {
            match candidate {
                firemage_outbound::transport::Target::Address(address) => ensure!(
                    !deny.is_match(rule.transport, &address.ip().to_string(), port),
                    "SOCKS resolved destination denied"
                ),
                firemage_outbound::transport::Target::Name(..) => ensure!(
                    deny.transport != rule.transport
                        || port < deny.ports.first
                        || port > deny.ports.last,
                    "SOCKS network denies require server DNS"
                ),
            }
        }
    }
    Ok(target)
}

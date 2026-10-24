use crate::{RulesReplacement, ServiceConnectionGrant, ServiceTransport};
use firemage_wire::NetworkPolicy;

/// Defragmentation must finish before a fragment exception can authorize its transport tuple.
pub(crate) fn render(
    update: &RulesReplacement,
    grants: &[ServiceConnectionGrant],
    broker_ports: &[u16],
) -> anyhow::Result<(String, String, String)> {
    let Some(pair) = update.network.identity(&update.attachment)?.for_ipv6(true) else {
        return Ok(Default::default());
    };
    let (guest, gateway) = (pair.guest(), pair.gateway());
    let mut incoming = Vec::new();
    let mut outgoing = Vec::new();
    for grant in grants.iter().filter(|grant| grant.family.is_ipv6()) {
        let protocol = match grant.transport {
            ServiceTransport::Tcp => "tcp",
            ServiceTransport::Udp => "udp",
        };
        incoming.push(format!(
            "{protocol} . {} . {} timeout 30s",
            grant.gateway_port, grant.guest_port
        ));
        outgoing.push(format!(
            "{protocol} . {} . {} timeout 30s",
            grant.guest_port, grant.gateway_port
        ));
    }
    let set = |name: &str, elements: Vec<String>| {
        let elements = if elements.is_empty() {
            String::new()
        } else {
            format!("elements = {{ {} }}", elements.join(", "))
        };
        format!(
            "set {name} {{ type inet_proto . inet_service . inet_service; flags timeout; timeout 30s; {elements} }}\n"
        )
    };
    let sets = set("leases_in6", incoming) + &set("leases_out6", outgoing);
    let errors = "meta l4proto ipv6-icmp icmpv6 type { 1, 2, 3, 4 } return;";
    let mut out = format!(
        "meta nfproto != ipv6 return; {errors} ip6 saddr {guest} ip6 daddr {gateway} meta l4proto tcp tcp flags & (syn | ack) != syn meta l4proto . th sport . th dport @leases_out6 accept;\n"
    );
    let mut input = format!(
        "meta nfproto != ipv6 return; {errors} ip6 saddr {gateway} ip6 daddr {guest} meta l4proto . th sport . th dport @leases_in6 accept;\n"
    );
    if !broker_ports.is_empty() {
        let ports = broker_ports
            .iter()
            .map(u16::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        out += &format!("ip6 saddr {guest} ip6 daddr {gateway} tcp dport {{ {ports} }} return;\n");
        input +=
            &format!("ip6 saddr {gateway} ip6 daddr {guest} tcp sport {{ {ports} }} return;\n");
    }
    match update.network.policy {
        NetworkPolicy::Unrestricted => {
            out += "return;\n";
            input += "return;\n";
        }
        NetworkPolicy::HostOnly {
            address6: Some(address),
            ..
        } => {
            out += &format!("ip6 saddr {guest} ip6 daddr {address} return;\n");
            input += &format!("ip6 saddr {address} ip6 daddr {guest} return;\n");
        }
        NetworkPolicy::FiremageOnly if !update.ports.is_empty() => {
            let ports = update
                .ports
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            out +=
                &format!("ip6 saddr {guest} ip6 daddr {gateway} tcp dport {{ {ports} }} return;\n");
            input +=
                &format!("ip6 saddr {gateway} ip6 daddr {guest} tcp sport {{ {ports} }} return;\n");
        }
        _ => {}
    }
    out += "goto denied_out;\n";
    input += "goto denied_in;\n";
    Ok((sets, out, input))
}

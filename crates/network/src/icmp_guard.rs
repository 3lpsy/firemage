use crate::{RulesReplacement, ServiceConnectionGrant};
use firemage_wire::{NetworkIdentity, NetworkPolicy};

pub(crate) const CONTROLS: &str = "exthdr rt exists goto denied6; meta l4proto ipv6-icmp icmpv6 type != { 1, 2, 3, 4, 128, 129 } goto denied6;";
const ERRORS: &str =
    "{ destination-unreachable, packet-too-big, time-exceeded, parameter-problem }";

/// Early error exceptions reach conntrack-aware guards; they are never counted as final accepts.
pub(crate) fn early(identity: &NetworkIdentity, policy: &NetworkPolicy) -> (String, String) {
    let Some(pair) = identity.for_ipv6(true) else {
        return (String::new(), String::new());
    };

    let mut out = format!(
        "ip6 saddr {} meta l4proto ipv6-icmp icmpv6 type {ERRORS} accept; ip6 daddr != {{ 2000::/3, fc00::/7 }} goto denied6; ip6 daddr {{ 2001::/32, 2002::/16 }} goto denied6;",
        pair.guest()
    );
    let mut incoming = format!(
        "ip6 daddr {} meta l4proto ipv6-icmp icmpv6 type {ERRORS} accept; ip6 saddr != {{ 2000::/3, fc00::/7 }} goto denied6; ip6 saddr {{ 2001::/32, 2002::/16 }} goto denied6;",
        pair.guest()
    );
    let peers = match policy {
        NetworkPolicy::Unrestricted => vec![None],
        NetworkPolicy::HostOnly {
            address6: Some(address),
            ..
        } => vec![Some(*address)],
        _ => Vec::new(),
    };
    for peer in peers {
        let destination = peer
            .map(|ip| format!("ip6 daddr {ip} "))
            .unwrap_or_default();
        let source = peer
            .map(|ip| format!("ip6 saddr {ip} "))
            .unwrap_or_default();
        out += &format!(
            "ip6 saddr {} {destination}exthdr frag exists accept;",
            pair.guest()
        );
        incoming += &format!(
            "ip6 daddr {} {source}exthdr frag exists accept;",
            pair.guest()
        );
    }
    (out, incoming)
}

fn quote(
    pair: firemage_wire::GuestGateway,
    reverse: bool,
    policy: &NetworkPolicy,
    ports: &[u16],
    broker_ports: &[u16],
    grants: &[ServiceConnectionGrant],
) -> String {
    let (guest, gateway) = (pair.guest(), pair.gateway());
    let mut entries = Vec::new();
    for direction in ["original", "reply"] {
        let (source, destination) = if reverse {
            ("daddr", "saddr")
        } else {
            ("saddr", "daddr")
        };
        let guest_tuple = format!("ct {direction} ip6 {source} {guest}");
        match policy {
            NetworkPolicy::Unrestricted => entries.push(guest_tuple.clone()),
            NetworkPolicy::HostOnly { .. } => {
                for target in policy
                    .host_addresses()
                    .into_iter()
                    .filter(|ip| ip.is_ipv6())
                {
                    entries.push(format!(
                        "{guest_tuple} ct {direction} ip6 {destination} {target}"
                    ));
                }
            }
            NetworkPolicy::FiremageOnly if !ports.is_empty() => {
                let port = if reverse { "proto-src" } else { "proto-dst" };
                let ports = ports
                    .iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                entries.push(format!("{guest_tuple} ct {direction} ip6 {destination} {gateway} ct protocol tcp ct {direction} {port} {{ {ports} }}"));
            }
            _ => {}
        }
        if !broker_ports.is_empty() {
            let port = if reverse { "proto-src" } else { "proto-dst" };
            let ports = broker_ports
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            entries.push(format!("{guest_tuple} ct {direction} ip6 {destination} {gateway} ct protocol tcp ct {direction} {port} {{ {ports} }}"));
        }
        for grant in grants.iter().filter(|grant| grant.family.is_ipv6()) {
            let protocol = match grant.transport {
                crate::ServiceTransport::Tcp => "tcp",
                crate::ServiceTransport::Udp => "udp",
            };
            let (source, destination) = if reverse {
                (grant.gateway_port, grant.guest_port)
            } else {
                (grant.guest_port, grant.gateway_port)
            };
            entries.push(format!("{guest_tuple} ct {direction} ip6 {destination_field} {gateway} ct protocol {protocol} ct {direction} proto-src {source} ct {direction} proto-dst {destination} ct protocol . ct {direction} proto-src . ct {direction} proto-dst @leases6", destination_field=if reverse {"saddr"} else {"daddr"}));
        }
    }
    entries
        .into_iter()
        .map(|entry| format!("ct state related {entry} accept;\n"))
        .collect()
}

pub(crate) fn rules(
    update: &RulesReplacement,
    grants: &[ServiceConnectionGrant],
    broker_ports: &[u16],
) -> anyhow::Result<String> {
    let (tap, table) = crate::identifiers(&update.id)?;
    let name = format!("{table}icmp");
    let identity = update.network.identity(&update.attachment)?;
    let mut rules = format!("add table inet {name}\nflush table inet {name}\n");
    let Some(pair) = identity.for_ipv6(true) else {
        return Ok(rules);
    };
    let mut incoming = quote(
        pair,
        true,
        &update.network.policy,
        &update.ports,
        broker_ports,
        grants,
    );
    let mut outgoing = quote(
        pair,
        false,
        &update.network.policy,
        &update.ports,
        broker_ports,
        grants,
    );
    if update.monitor.is_some() {
        incoming = incoming.replace(" accept;", " counter accept comment \"icmp-error\";");
        outgoing = outgoing.replace(" accept;", " counter accept comment \"icmp-error\";");
    }
    let denied_out = crate::denial::inet(update.monitor, true);
    let denied_in = crate::denial::inet(update.monitor, false);
    let leases = grants
        .iter()
        .filter(|grant| grant.family.is_ipv6())
        .flat_map(|grant| {
            let protocol = match grant.transport {
                crate::ServiceTransport::Tcp => "tcp",
                crate::ServiceTransport::Udp => "udp",
            };
            [
                format!(
                    "{protocol} . {} . {} timeout 30s",
                    grant.guest_port, grant.gateway_port
                ),
                format!(
                    "{protocol} . {} . {} timeout 30s",
                    grant.gateway_port, grant.guest_port
                ),
            ]
        })
        .collect::<Vec<_>>();
    let elements = if leases.is_empty() {
        String::new()
    } else {
        format!("elements = {{ {} }}", leases.join(", "))
    };
    rules += &format!(
        "table inet {name} {{\nset leases6 {{ type inet_proto . inet_service . inet_service; flags timeout; timeout 30s; {elements} }}\nchain denied_out {{ {denied_out} }}\nchain denied_in {{ {denied_in} }}\nchain from_guest {{\n{outgoing}goto denied_out;\n}}\nchain to_guest {{\n{incoming}goto denied_in;\n}}\n"
    );
    for (chain, hook, scope, target, guest_field) in [
        ("ingress", "prerouting", "iifname", "from_guest", "saddr"),
        ("forward", "forward", "oifname", "to_guest", "daddr"),
        ("output", "output", "oifname", "to_guest", "daddr"),
    ] {
        let priority = if hook == "prerouting" { -149 } else { 0 };
        let denied = if hook == "prerouting" {
            "denied_out"
        } else {
            "denied_in"
        };
        rules += &format!(
            "chain {chain} {{ type filter hook {hook} priority {priority}; policy accept; {scope} != \"{tap}\" return; meta nfproto != ipv6 return; exthdr rt exists goto {denied}; meta l4proto ipv6-icmp icmpv6 type != {{ 1, 2, 3, 4, 128, 129 }} goto {denied}; meta l4proto ipv6-icmp icmpv6 type {ERRORS} ip6 {guest_field} {} jump {target}; meta l4proto ipv6-icmp icmpv6 type {ERRORS} goto {denied}; }}\n",
            pair.guest()
        );
    }
    rules += "}\n";
    Ok(rules)
}

use crate::{RulesReplacement, ServiceConnectionGrant, ServiceTransport};

// Pin the socket before checking its mark, so closing it cannot redirect this packet to a reused port.
fn entry(
    gateway: std::net::IpAddr,
    guest: std::net::IpAddr,
    grant: &ServiceConnectionGrant,
) -> String {
    let (source, destination, mark) = (grant.guest_port, grant.gateway_port, grant.socket_mark);
    let family = if guest.is_ipv6() { "ip6" } else { "ip" };
    let endpoint = std::net::SocketAddr::new(gateway, destination);
    let source = if source == 0 {
        String::new()
    } else {
        format!("udp sport {source} ")
    };
    let tuple =
        format!("{family} saddr {guest} {family} daddr {gateway} {source}udp dport {destination}");
    format!(
        "{tuple} tproxy {family} to {endpoint} socket mark {mark} accept;\n{tuple} goto denied_out;\n"
    )
}

pub(crate) fn rules(
    update: &RulesReplacement,
    grants: &[ServiceConnectionGrant],
    broker_ports: &[u16],
) -> anyhow::Result<String> {
    let (tap, table) = crate::identifiers(&update.id)?;
    let name = format!("{table}services");
    let identity = update.network.identity(&update.attachment)?;
    let mut entries = String::new();
    let mut fallback = String::new();
    for pair in identity.pairs() {
        for grant in grants.iter().filter(|grant| {
            grant.transport == ServiceTransport::Udp && grant.family.is_ipv6() == pair.is_ipv6()
        }) {
            entries += &entry(pair.gateway(), pair.guest(), grant);
        }
        let baseline_allows = matches!(
            update.network.policy,
            firemage_wire::NetworkPolicy::Unrestricted
        ) || update
            .network
            .policy
            .host_addresses()
            .contains(&pair.gateway());
        if !baseline_allows {
            let family = if pair.is_ipv6() { "ip6" } else { "ip" };
            fallback += &format!(
                "{family} saddr {} {family} daddr {} meta l4proto udp goto denied_out;\n",
                pair.guest(),
                pair.gateway()
            );
        }
    }
    let (sets, ipv6_out, ipv6_in) = crate::ipv6_guard::render(update, grants, broker_ports)?;
    let denied_out = crate::denial::inet(update.monitor, true);
    let denied_in = crate::denial::inet(update.monitor, false);
    Ok(format!(
        "add table inet {name}\nflush table inet {name}\ntable inet {name} {{\nchain denied_out {{ {denied_out} }}\nchain denied_in {{ {denied_in} }}\n{sets}\nchain ingress {{ type filter hook prerouting priority -150; policy accept;\niifname != \"{tap}\" return;\n{entries}{fallback}{ipv6_out}}}\nchain output {{ type filter hook output priority -150; policy accept; oifname != \"{tap}\" return; {ipv6_in} }}\nchain forward {{ type filter hook forward priority -150; policy accept; oifname != \"{tap}\" return; {ipv6_in} }}\n}}\n"
    ))
}

// Check kernel support without publishing a listener or changing host rules.
pub async fn ensure_udp_service_support(
    family: firemage_network_types::AddressFamily,
) -> anyhow::Result<()> {
    let mut rules = String::from(
        "add table inet firemage_service_probe\nadd chain inet firemage_service_probe input { type filter hook prerouting priority -150; policy accept; }\n",
    );
    for (gateway, guest, candidate) in [
        (
            "192.0.2.1",
            "192.0.2.2",
            firemage_network_types::AddressFamily::Ipv4,
        ),
        (
            "fd00::1",
            "fd00::2",
            firemage_network_types::AddressFamily::Ipv6,
        ),
    ] {
        if candidate != family {
            continue;
        }
        let grant = ServiceConnectionGrant {
            family,
            transport: ServiceTransport::Udp,
            gateway_port: 40000,
            guest_port: 40001,
            socket_mark: 1,
        };
        let entry = entry(gateway.parse()?, guest.parse()?, &grant);
        rules += &format!(
            "add rule inet firemage_service_probe input {}\n",
            entry.lines().next().unwrap()
        );
    }
    crate::live::nft_check(&rules).await.map_err(|error| {
        anyhow::anyhow!(
            "UDP services require IPv4/IPv6 nftables TPROXY and socket-mark support: {error}"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn socket_is_pinned_before_mark_check_and_failed_lookup_has_explicit_drop() {
        let output = entry(
            "192.0.2.1".parse().unwrap(),
            "192.0.2.2".parse().unwrap(),
            &ServiceConnectionGrant {
                family: firemage_network_types::AddressFamily::Ipv4,
                transport: ServiceTransport::Udp,
                gateway_port: 40000,
                guest_port: 40001,
                socket_mark: 42,
            },
        );
        assert!(output.contains(
            "udp sport 40001 udp dport 40000 tproxy ip to 192.0.2.1:40000 socket mark 42 accept;"
        ));
        assert!(output.ends_with("udp sport 40001 udp dport 40000 goto denied_out;\n"));
        assert!(!output.contains("timeout"));
    }
}

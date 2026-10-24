use super::{elements, states, udp_active};

pub(crate) fn render(id: &str, rules: String) -> anyhow::Result<String> {
    let states = states().lock().expect("service network state");
    let Some(state) = states.get(id) else {
        return Ok(rules);
    };
    if state.grants.is_empty() && state.broker_ports.is_empty() {
        return Ok(rules);
    }
    let identity = state.context.network.identity(&state.context.attachment)?;
    let mut inbound = String::new();
    let mut outbound = String::new();
    let mut sets = String::new();
    for pair in identity.pairs() {
        let (gateway, guest) = (pair.gateway(), pair.guest());
        let (family, suffix, address_type) = if pair.is_ipv6() {
            ("ip6", "6", "ipv6_addr")
        } else {
            ("ip", "", "ipv4_addr")
        };
        if !state.broker_ports.is_empty() {
            let ports = state
                .broker_ports
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            outbound += &format!(
                "{family} saddr {guest} {family} daddr {gateway} tcp dport {{ {ports} }} accept comment \"broker-out\";\n"
            );
            inbound += &format!(
                "{family} saddr {gateway} {family} daddr {guest} tcp sport {{ {ports} }} accept comment \"broker-in\";\n"
            );
        }
        for grant in state
            .grants
            .values()
            .filter(|grant| grant.guest_port == 0 && grant.family.is_ipv6() == pair.is_ipv6())
        {
            outbound += &format!(
                "{family} saddr {guest} {family} daddr {gateway} udp dport {} accept comment \"socks-udp-admit\";\n",
                grant.gateway_port
            );
        }
        let fragment_in = if pair.is_ipv6() {
            "exthdr frag exists"
        } else {
            "meta l4proto udp ip frag-off & 0x1fff != 0"
        };
        let fragment_out = if pair.is_ipv6() {
            "exthdr frag exists"
        } else {
            "meta l4proto udp ip frag-off & 0x3fff != 0"
        };
        inbound += &format!(
            "{family} saddr {gateway} {family} daddr {guest} meta l4proto . th sport . th dport @service_in{suffix} accept comment \"service-in\";\n{family} saddr {gateway} {family} daddr @service_udp_active{suffix} {fragment_in} accept comment \"service-udp-fragments-in\";\n"
        );
        outbound += &format!(
            "{family} saddr {guest} {family} daddr {gateway} tcp flags & (syn | ack) != syn meta l4proto . th sport . th dport @service_out{suffix} accept comment \"service-tcp-out\";\n{family} saddr {guest} {family} daddr {gateway} meta l4proto udp meta l4proto . th sport . th dport @service_out{suffix} accept comment \"service-udp-out\";\n{family} saddr @service_udp_active{suffix} {family} daddr {gateway} {fragment_out} accept comment \"service-udp-fragments-out\";\n"
        );
        if !pair.is_ipv6() {
            inbound += &format!(
                "ether type arp arp saddr ip {gateway} arp daddr ip {guest} accept comment \"service-arp-in\";\n"
            );
            outbound += &format!(
                "ether type arp arp saddr ip {guest} arp daddr ip {gateway} accept comment \"service-arp-out\";\n"
            );
        }
        let set_elements = |elements: String| {
            if elements.is_empty() {
                String::new()
            } else {
                format!(" elements = {{ {elements} }}")
            }
        };
        let incoming = set_elements(elements(state, false, pair.is_ipv6()));
        let outgoing = set_elements(elements(state, true, pair.is_ipv6()));
        let udp = udp_active(state, pair.is_ipv6());
        let udp_elements = if udp.is_empty() {
            String::new()
        } else {
            format!(" elements = {{ {udp} }}")
        };
        sets += &format!(
            "set service_in{suffix} {{ type inet_proto . inet_service . inet_service; flags timeout; timeout 30s;{incoming} }}\nset service_out{suffix} {{ type inet_proto . inet_service . inet_service; flags timeout; timeout 30s;{outgoing} }}\nset service_udp_active{suffix} {{ type {address_type}; flags timeout; timeout 30s;{udp_elements} }}\n"
        );
    }
    let marker = format!("ether saddr != {}", state.context.attachment.mac()?);
    let boundary = rules
        .match_indices(&marker)
        .find_map(|(start, _)| {
            let end = start + rules[start..].find(';')? + 1;
            rules[start..end].contains(" drop").then_some(end)
        })
        .ok_or_else(|| anyhow::anyhow!("missing network anti-spoof drop rule"))?;
    let mut next = rules;
    next.insert_str(boundary, &format!("\n{outbound}"));
    let egress = next
        .find("chain egress {")
        .ok_or_else(|| anyhow::anyhow!("missing egress chain"))?;
    let boundary = egress
        + next[egress..]
            .find("policy drop;")
            .ok_or_else(|| anyhow::anyhow!("missing egress policy"))?
        + "policy drop;".len();
    next.insert_str(boundary, &format!("\n{inbound}"));
    let chain = next
        .find("chain ingress {")
        .ok_or_else(|| anyhow::anyhow!("missing ingress chain"))?;
    next.insert_str(chain, &sets);
    Ok(next)
}

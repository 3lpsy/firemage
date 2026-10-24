use firemage_wire::{NetworkAttachment, NetworkPolicy, NetworkSpec};

/// Monitored rule set: every rule counts under a `comment` label and, when `group` is set,
/// each chain's drops are logged to that nflog group at most `rate` packets per second
/// (over-limit packets still drop). `None` keeps counters only (nflog unavailable).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRules {
    pub group: Option<u16>,
    pub rate: u32,
}

/// Rule labels the counter reader keys on, in chain order.
pub const RULE_LABELS: [&str; 10] = [
    "spoof",
    "arp-out",
    "proxy",
    "host-only",
    "unrestricted",
    "denied",
    "arp-in",
    "proxy-in",
    "host-in",
    "any-in",
];

pub fn rules(
    tap: &str,
    table: &str,
    spec: &NetworkSpec,
    attachment: &NetworkAttachment,
) -> anyhow::Result<String> {
    rules_with_ports(tap, table, spec, attachment, &[])
}
pub fn rules_with_ports(
    tap: &str,
    table: &str,
    spec: &NetworkSpec,
    attachment: &NetworkAttachment,
    ports: &[u16],
) -> anyhow::Result<String> {
    rules_monitored(tap, table, spec, attachment, ports, None)
}
/// `None` yields the plain rule text; `Some` adds counters and rate-limited nflog rules.
pub fn rules_monitored(
    tap: &str,
    table: &str,
    spec: &NetworkSpec,
    attachment: &NetworkAttachment,
    ports: &[u16],
    monitor: Option<MonitorRules>,
) -> anyhow::Result<String> {
    anyhow::ensure!(ports.iter().all(|p| *p >= 1024), "invalid egress port");
    if let Some(monitor) = monitor {
        anyhow::ensure!(monitor.rate >= 10, "invalid nflog rate");
    }
    let port_set = ports
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    spec.validate()?;
    anyhow::ensure!(
        !tap.is_empty()
            && tap.len() <= 15
            && !table.is_empty()
            && table.len() <= 32
            && tap.bytes().all(|b| b.is_ascii_alphanumeric())
            && table.bytes().all(|b| b.is_ascii_alphanumeric()),
        "invalid generated network identifiers"
    );
    let identity = spec.identity(attachment)?;
    let mac = attachment.mac()?;
    // Monitored rules count and carry a label; nft wants the comment after the verdict.
    let verdict = |verdict: &str, label: &str| match monitor {
        Some(_) => format!(" counter {verdict} comment \"{label}\";"),
        None => format!(" {verdict};"),
    };
    let accept = |body: String, label: &str| format!("{body}{}", verdict("accept", label));
    let mut allowed = String::new();
    let mut inbound = String::new();
    let mut arp = String::new();
    for pair in identity.pairs() {
        let (guest, gateway) = (pair.guest(), pair.gateway());
        let family = if pair.is_ipv6() { "ip6" } else { "ip" };
        if !pair.is_ipv6() && !matches!(spec.policy, NetworkPolicy::Isolated) {
            arp += &accept(
                format!("ether type arp arp saddr ip {guest} arp daddr ip {gateway}"),
                "arp-out",
            );
            inbound += &accept(
                format!("ether type arp arp saddr ip {gateway} arp daddr ip {guest}"),
                "arp-in",
            );
        }
        match spec.policy {
            NetworkPolicy::Isolated => {}
            NetworkPolicy::FiremageOnly if !ports.is_empty() => {
                allowed += &accept(
                    format!(
                        "{family} saddr {guest} {family} daddr {gateway} tcp dport {{ {port_set} }}"
                    ),
                    "proxy",
                );
                inbound += &accept(
                    format!(
                        "{family} saddr {gateway} {family} daddr {guest} tcp sport {{ {port_set} }}"
                    ),
                    "proxy-in",
                );
            }
            NetworkPolicy::HostOnly { .. } => {
                for address in spec
                    .policy
                    .host_addresses()
                    .into_iter()
                    .filter(|ip| ip.is_ipv6() == pair.is_ipv6())
                {
                    allowed += &accept(
                        format!("{family} saddr {guest} {family} daddr {address}"),
                        "host-only",
                    );
                    inbound += &accept(
                        format!("{family} saddr {address} {family} daddr {guest}"),
                        "host-in",
                    );
                }
            }
            NetworkPolicy::Unrestricted => {
                allowed += &accept(format!("{family} saddr {guest}"), "unrestricted");
                inbound += &accept(format!("{family} daddr {guest}"), "any-in");
            }
            NetworkPolicy::FiremageOnly => {}
        }
    }
    let ipv6_security = if identity.for_ipv6(true).is_some() {
        crate::icmp_guard::CONTROLS
    } else {
        ""
    };
    let (ipv6_out, ipv6_in) = crate::icmp_guard::early(&identity, &spec.policy);
    // `limit` is a match: over-limit packets miss the log rule and drop by chain policy.
    let log = |label: &str| match monitor {
        Some(MonitorRules {
            group: Some(group),
            rate,
        }) => format!(
            "limit rate {rate}/second burst {} packets log group {group} snaplen 128 comment \"{label}\";",
            (rate / 10).max(1)
        ),
        _ => String::new(),
    };
    let spoof_log = match monitor {
        Some(MonitorRules { group: Some(_), .. }) => {
            format!("ether saddr != {mac} {}", log("spoof-log"))
        }
        _ => String::new(),
    };
    let spoof = format!("ether saddr != {mac}{}", verdict("drop", "spoof"));
    let denied = match monitor {
        Some(_) => format!("counter comment \"denied\"; {}", log("denied-log")),
        None => String::new(),
    };
    let denied6 = if identity.for_ipv6(true).is_some() {
        format!(
            "chain denied6 {{ {}{} }}",
            log("denied-log"),
            verdict("drop", "denied")
        )
    } else {
        String::new()
    };
    Ok(format!(
        r#"table netdev {table} {{
    chain ingress {{
        type filter hook ingress device "{tap}" priority -500; policy drop;
        {spoof_log}
        {ipv6_security}
        {spoof}
        {ipv6_out}
        {arp} {allowed}
        {denied}
    }}
    chain egress {{
        type filter hook egress device "{tap}" priority -500; policy drop;
        {ipv6_security}
        {ipv6_in}
        {inbound}
        {denied}
    }}
    {denied6}
}}
"#
    ))
}

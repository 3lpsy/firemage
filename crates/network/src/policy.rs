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
    anyhow::ensure!(
        spec.subnet.contains(&attachment.address)
            && attachment.address != spec.gateway
            && attachment.address != spec.subnet.network()
            && attachment.address != spec.subnet.broadcast(),
        "VM address must be usable in subnet and differ from gateway"
    );
    let parts: Vec<_> = attachment.mac.split(':').collect();
    anyhow::ensure!(
        parts.len() == 6
            && parts
                .iter()
                .all(|p| p.len() == 2 && u8::from_str_radix(p, 16).is_ok()),
        "invalid MAC address"
    );
    // Monitored rules count and carry a label; nft wants the comment after the verdict.
    let verdict = |verdict: &str, label: &str| match monitor {
        Some(_) => format!(" counter {verdict} comment \"{label}\";"),
        None => format!(" {verdict};"),
    };
    let accept = |body: String, label: &str| format!("{body}{}", verdict("accept", label));
    // Filter at TAP ingress, before host input, forwarding or bridge decisions.
    let allowed = match spec.policy {
        NetworkPolicy::Isolated => String::new(),
        NetworkPolicy::FiremageOnly => {
            if ports.is_empty() {
                String::new()
            } else {
                accept(
                    format!(
                        "ip saddr {} ip daddr {} tcp dport {{ {port_set} }}",
                        attachment.address, spec.gateway
                    ),
                    "proxy",
                )
            }
        }
        NetworkPolicy::HostOnly { address } => accept(
            format!("ip saddr {} ip daddr {address}", attachment.address),
            "host-only",
        ),
        NetworkPolicy::Unrestricted => {
            accept(format!("ip saddr {}", attachment.address), "unrestricted")
        }
    };
    let arp = if matches!(spec.policy, NetworkPolicy::Isolated) {
        String::new()
    } else {
        accept(
            format!(
                "ether type arp arp saddr ip {} arp daddr ip {}",
                attachment.address, spec.gateway
            ),
            "arp-out",
        )
    };
    let arp_in = accept(
        format!(
            "ether type arp arp saddr ip {} arp daddr ip {}",
            spec.gateway, attachment.address
        ),
        "arp-in",
    );
    let inbound = match spec.policy {
        NetworkPolicy::Isolated => String::new(),
        NetworkPolicy::FiremageOnly => {
            let tcp = if ports.is_empty() {
                String::new()
            } else {
                accept(
                    format!(
                        "ip saddr {} ip daddr {} tcp sport {{ {port_set} }}",
                        spec.gateway, attachment.address
                    ),
                    "proxy-in",
                )
            };
            format!("{arp_in} {tcp}")
        }
        NetworkPolicy::HostOnly { address } => format!(
            "{arp_in} {}",
            accept(
                format!("ip saddr {address} ip daddr {}", attachment.address),
                "host-in"
            )
        ),
        NetworkPolicy::Unrestricted => format!(
            "{arp_in} {}",
            accept(format!("ip daddr {}", attachment.address), "any-in")
        ),
    };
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
            format!("ether saddr != {} {}", attachment.mac, log("spoof-log"))
        }
        _ => String::new(),
    };
    let spoof = format!(
        "ether saddr != {}{}",
        attachment.mac,
        verdict("drop", "spoof")
    );
    let denied = match monitor {
        Some(_) => format!("counter comment \"denied\"; {}", log("denied-log")),
        None => String::new(),
    };
    Ok(format!(
        r#"table netdev {table} {{
    chain ingress {{
        type filter hook ingress device "{tap}" priority -500; policy drop;
        {spoof_log}
        {spoof}
        {arp} {allowed}
        {denied}
    }}
    chain egress {{
        type filter hook egress device "{tap}" priority -500; policy drop;
        {inbound}
        {denied}
    }}
}}
"#
    ))
}

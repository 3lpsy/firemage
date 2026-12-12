use firemage_wire::{NetworkAttachment, NetworkPolicy, NetworkSpec};

fn network(policy: NetworkPolicy) -> (NetworkSpec, NetworkAttachment) {
    (
        NetworkSpec {
            subnet6: None,
            gateway6: None,
            name: "jobs".into(),
            subnet: Some("172.30.0.0/24".parse().unwrap()),
            gateway: Some("172.30.0.1".parse().unwrap()),
            policy,
        },
        NetworkAttachment {
            address6: None,
            network: "jobs".into(),
            address: Some("172.30.0.2".parse().unwrap()),
            mac: Some("02:00:00:00:00:02".into()),
        },
    )
}

#[test]
fn isolated_and_host_only_rules_drop_unapproved_ingress() {
    let (mut spec, attachment) = network(NetworkPolicy::Isolated);
    let isolated =
        firemage_network::rules("fm0123456789", "fm0123456789", &spec, &attachment).unwrap();
    assert!(isolated.contains("hook ingress device \"fm0123456789\""));
    assert!(isolated.contains("policy drop;"));
    assert!(!isolated.contains("accept"));
    spec.policy = NetworkPolicy::HostOnly {
        address6: None,
        address: Some("192.0.2.10".parse().unwrap()),
    };
    let host = firemage_network::rules("fm0123456789", "fm0123456789", &spec, &attachment).unwrap();
    assert!(host.contains("policy drop;"));
    assert!(host.contains("ip saddr 172.30.0.2 ip daddr 192.0.2.10 accept;"));
    assert!(host.contains("arp saddr ip 172.30.0.2 arp daddr ip 172.30.0.1 accept;"));
    assert!(host.contains("hook egress device \"fm0123456789\""));
    assert!(host.contains("ip saddr 192.0.2.10 ip daddr 172.30.0.2 accept;"));
}

#[test]
fn policy_rejects_unusable_addresses_and_rule_injection() {
    let (mut spec, mut attachment) = network(NetworkPolicy::Isolated);
    for address in ["172.30.0.0", "172.30.0.1", "172.30.0.255", "172.31.0.2"] {
        attachment.address = Some(address.parse().unwrap());
        assert!(
            firemage_network::rules("fm0123456789", "fm0123456789", &spec, &attachment).is_err()
        );
    }
    attachment.address = Some("172.30.0.2".parse().unwrap());
    for identifier in ["tap; accept", "tap\"", "tap\n}"] {
        assert!(firemage_network::rules(identifier, "safe", &spec, &attachment).is_err());
        assert!(firemage_network::rules("safe", identifier, &spec, &attachment).is_err());
    }
    for gateway in ["172.30.0.0", "172.30.0.255", "172.31.0.1"] {
        spec.gateway = Some(gateway.parse().unwrap());
        assert!(spec.validate().is_err());
    }
    spec.gateway = Some("172.30.0.1".parse().unwrap());
    spec.subnet = Some("172.30.0.0/31".parse().unwrap());
    assert!(spec.validate().is_err());
}

#[test]
fn firemage_only_permits_only_registered_tcp_ports_on_gateway() {
    let (spec, attachment) = network(NetworkPolicy::FiremageOnly);
    let rules = firemage_network::rules_with_ports(
        "fm0123456789",
        "fm0123456789",
        &spec,
        &attachment,
        &[3128, 5432],
    )
    .unwrap();
    assert!(
        rules.contains("ip saddr 172.30.0.2 ip daddr 172.30.0.1 tcp dport { 3128, 5432 } accept;")
    );
    assert!(
        rules.contains("ip saddr 172.30.0.1 ip daddr 172.30.0.2 tcp sport { 3128, 5432 } accept;")
    );
    assert!(!rules.contains("udp"));
    assert!(!rules.contains("ip6"));
    let denied =
        firemage_network::rules("fm0123456789", "fm0123456789", &spec, &attachment).unwrap();
    assert!(!denied.contains("tcp"));
    assert_eq!(denied.matches("policy drop").count(), 2);
}

#[test]
fn tap_mac_is_stable_local_unicast_and_vm_specific() {
    let mac = firemage_network::tap_mac("01234567-89ab-cdef-0123-456789abcdef").unwrap();
    assert_eq!(mac, "02:01:23:45:67:89");
    let first = u8::from_str_radix(mac.split(':').next().unwrap(), 16).unwrap();
    assert_eq!(first & 3, 2);
    assert_eq!(
        mac,
        firemage_network::tap_mac("01234567-89AB-CDEF-0123-456789ABCDEF").unwrap()
    );
    assert_ne!(
        mac,
        firemage_network::tap_mac("11234567-89ab-cdef-0123-456789abcdef").unwrap()
    );
    assert!(firemage_network::tap_mac("invalid").is_err());
}

#[test]
fn monitored_rules_count_every_rule_and_log_drops_per_chain() {
    let (spec, attachment) = network(NetworkPolicy::FiremageOnly);
    let plain = firemage_network::rules_with_ports(
        "fm0123456789",
        "fm0123456789",
        &spec,
        &attachment,
        &[3128],
    )
    .unwrap();
    let unmonitored = firemage_network::rules_monitored(
        "fm0123456789",
        "fm0123456789",
        &spec,
        &attachment,
        &[3128],
        None,
    )
    .unwrap();
    assert_eq!(plain, unmonitored);
    assert!(!plain.contains("counter") && !plain.contains("log group"));
    let monitor = firemage_network::MonitorRules {
        group: Some(4097),
        rate: 2000,
    };
    let monitored = firemage_network::rules_monitored(
        "fm0123456789",
        "fm0123456789",
        &spec,
        &attachment,
        &[3128],
        Some(monitor),
    )
    .unwrap();
    for label in ["arp-out", "proxy", "arp-in", "proxy-in"] {
        assert!(
            monitored.contains(&format!("counter accept comment \"{label}\";")),
            "{label}"
        );
    }
    assert!(monitored.contains("counter drop comment \"spoof\";"));
    assert_eq!(monitored.matches("counter comment \"denied\";").count(), 2);
    assert_eq!(monitored.matches("log group 4097 snaplen 128").count(), 3);
    assert_eq!(monitored.matches("comment \"spoof-log\"").count(), 1);
    assert_eq!(monitored.matches("comment \"denied-log\"").count(), 2);
    assert!(monitored.contains("limit rate 2000/second burst 200 packets log group"));
    let accepts = monitored.matches("counter accept").count();
    assert_eq!(monitored.matches(" counter ").count(), accepts + 3);
    // Every accept rule carries a counter; the MAC-pin log stays in the ingress chain only.
    let ingress = &monitored[..monitored.find("chain egress").unwrap()];
    assert!(ingress.contains("spoof-log"));
    assert!(!monitored[monitored.find("chain egress").unwrap()..].contains("spoof"));
    let counters_only = firemage_network::rules_monitored(
        "fm0123456789",
        "fm0123456789",
        &spec,
        &attachment,
        &[3128],
        Some(firemage_network::MonitorRules {
            group: None,
            rate: 2000,
        }),
    )
    .unwrap();
    assert!(!counters_only.contains("log group"));
    assert_eq!(counters_only.matches(" counter ").count(), accepts + 3);
    let mut labels: Vec<_> = firemage_network::RULE_LABELS.to_vec();
    labels.dedup();
    assert_eq!(labels.len(), firemage_network::RULE_LABELS.len());
}

/// nft only accepts `comment` as the last clause of a rule; a verdict after it is a syntax error.
#[test]
fn monitored_rule_comments_are_the_last_clause() {
    for policy in [
        NetworkPolicy::FiremageOnly,
        NetworkPolicy::Unrestricted,
        NetworkPolicy::HostOnly {
            address6: None,
            address: Some("198.19.0.9".parse().unwrap()),
        },
    ] {
        let (spec, attachment) = network(policy);
        let monitor = firemage_network::MonitorRules {
            group: Some(4097),
            rate: 2000,
        };
        let rules = firemage_network::rules_monitored(
            "fm0123456789",
            "fm0123456789",
            &spec,
            &attachment,
            &[3128],
            Some(monitor),
        )
        .unwrap();
        for rule in rules.split(';').map(str::trim) {
            if let Some(tail) = rule.split(" comment ").nth(1) {
                assert!(
                    tail.starts_with('"') && tail.ends_with('"') && tail.matches('"').count() == 2,
                    "comment must end the rule: {rule}"
                );
            }
        }
    }
}

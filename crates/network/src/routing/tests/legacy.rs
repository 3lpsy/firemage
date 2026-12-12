use super::super::legacy_syntax::ensure_matches;
use firemage_wire::{NetworkAttachment, NetworkSpec};
use serde_json::json;

#[test]
fn legacy_fingerprint_preserves_rule_boundaries_and_rejects_extra_authority() {
    let expected = "table netdev proof { chain ingress { type filter hook ingress device \"lo\" priority -500; policy drop; ether type arp arp saddr ip 198.18.0.2 accept; tcp dport { 3128, 2222 } accept; } }";
    let observed = "table netdev proof {\nchain ingress {\ntype filter hook ingress device \"lo\" priority -500; policy drop;\narp saddr ip 198.18.0.2 accept\ntcp dport { 2222, 3128 } accept\n}\n}\n";
    ensure_matches(expected, observed).unwrap();
    for observed in [
        observed.replace(
            "arp saddr ip 198.18.0.2 accept",
            "arp saddr ip 198.18.0.2\naccept",
        ),
        observed.replace("policy drop", "policy accept"),
        observed.replace("tcp dport", "counter accept\ntcp dport"),
    ] {
        assert!(ensure_matches(expected, &observed).is_err());
    }
}

#[test]
fn legacy_mismatch_reports_first_chain_statement_with_bounded_contents() {
    let expected =
        "table netdev proof { chain ingress { tcp dport { 3128, 19090, 19091 } accept; drop; } }";
    let observed = expected.replace("19091", "19092");
    let error = ensure_matches(expected, &observed).unwrap_err().to_string();
    assert!(error.contains("table netdev proof chain ingress item 0"));
    assert!(error.contains("expected [tcp dport { 19090 , 19091 , 3128 } accept]"));
    assert!(error.contains("observed [tcp dport { 19090 , 19092 , 3128 } accept]"));
    assert!(!error.contains("drop"));
    let oversized = format!(
        "table netdev proof {{ chain ingress {{ log prefix \"{}\"; }} }}",
        "x".repeat(10_000)
    );
    let error = ensure_matches(expected, &oversized)
        .unwrap_err()
        .to_string();
    assert!(error.len() < 1_400);
    let extra = expected.replace(" } }", " } set service_in6 { type inet_service; } }");
    let error = ensure_matches(expected, &extra).unwrap_err().to_string();
    assert!(error.contains("expected [<absent>], observed [object set service_in6]"));
}

#[test]
#[ignore = "requires unprivileged user/network namespaces and nftables kernel support"]
fn legacy_fingerprint_accepts_actual_kernel_rendering() {
    for mode in ["isolated", "firemage-only", "host-only", "unrestricted"] {
        for family in ["ipv4", "ipv6", "dual"] {
            for monitor in [
                None,
                Some(crate::MonitorRules {
                    group: None,
                    rate: 2000,
                }),
                Some(crate::MonitorRules {
                    group: Some(4096),
                    rate: 2000,
                }),
            ] {
                let id = "01234567-89ab-cdef-0123-456789abcdef";
                let (_, table) = crate::identifiers(id).unwrap();
                let mut value = json!({"name":"legacy", "subnet":"198.18.10.0/24", "gateway":"198.18.10.1", "policy":{"mode":"firemage-only"}});
                let mut attached =
                    json!({"network":"legacy", "address":"198.18.10.2", "mac":"02:00:00:00:00:02"});
                if family != "ipv4" {
                    value["subnet6"] = json!("fd70::/64");
                    value["gateway6"] = json!("fd70::1");
                    attached["address6"] = json!("fd70::2");
                }
                if family == "ipv6" {
                    value.as_object_mut().unwrap().remove("subnet");
                    value.as_object_mut().unwrap().remove("gateway");
                    attached.as_object_mut().unwrap().remove("address");
                }
                value["policy"] = json!({"mode":mode});
                if mode == "host-only" {
                    if family != "ipv6" {
                        value["policy"]["address"] = json!("198.18.10.1");
                    }
                    if family != "ipv4" {
                        value["policy"]["address6"] = json!("fd70::1");
                    }
                }
                let network: NetworkSpec = serde_json::from_value(value).unwrap();
                let attachment: NetworkAttachment = serde_json::from_value(attached).unwrap();
                let update = crate::RulesReplacement {
                    routing: crate::RoutingContext::new(std::path::Path::new("/tmp"), 61822, 100)
                        .unwrap(),
                    id: id.into(),
                    network: network.clone(),
                    attachment: attachment.clone(),
                    ports: vec![3128, 2222],
                    monitor,
                };
                let mut expected = crate::rules_monitored(
                    "lo",
                    &table,
                    &network,
                    &attachment,
                    &update.ports,
                    monitor,
                )
                .unwrap();
                expected += &crate::udp_guard::rules(&update, &[], &[]).unwrap();
                expected += &crate::icmp_guard::rules(&update, &[], &[]).unwrap();
                let directory = tempfile::tempdir().unwrap();
                let script = directory.path().join("legacy.nft");
                std::fs::write(&script, &expected).unwrap();
                let output = std::process::Command::new("unshare")
                .args([
                    "--user",
                    "--map-root-user",
                    "--net",
                    "/bin/sh",
                    "-c",
                    "nft -f \"$1\" && nft --stateless --numeric --numeric-priority list ruleset",
                    "legacy-fixture",
                ])
                .arg(&script)
                .output()
                .unwrap();
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let observed = String::from_utf8(output.stdout).unwrap();
                if let Err(error) = ensure_matches(&expected, &observed) {
                    std::fs::write(directory.path().join("observed.nft"), &observed).unwrap();
                    let retained = directory.keep();
                    panic!(
                        "{error:#}; mode={mode} family={family} monitor={monitor:?}; proof fixture retained at {}",
                        retained.display()
                    );
                }
                assert!(
                    ensure_matches(&expected, &observed.replace("policy drop", "policy accept"))
                        .is_err()
                );
                if observed.contains("burst 5 packets") {
                    assert!(
                        ensure_matches(
                            &expected,
                            &observed.replace("burst 5 packets", "burst 6 packets")
                        )
                        .is_err()
                    );
                }
            }
        }
    }
}

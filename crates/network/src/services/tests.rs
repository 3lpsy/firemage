use super::*;
use firemage_wire::{NetworkAttachment, NetworkPolicy, NetworkSpec};

mod guard_replacement;
mod recovery;

#[test]
#[ignore = "requires unshare user/network namespaces and nft kernel support"]
fn generated_ipv6_rules_pass_real_nft_kernel_validation() {
    validate_kernel_rules(true);
}

#[test]
#[ignore = "requires unshare user/network namespaces and nft kernel support"]
fn generated_ipv6_tcp_rules_pass_real_nft_kernel_validation() {
    validate_kernel_rules(false);
}

fn validate_kernel_rules(udp_and_logging: bool) {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let id = if udp_and_logging {
        "11111111-2222-4333-8444-999999999986"
    } else {
        "11111111-2222-4333-8444-999999999985"
    };
    let mut update = context(
        id,
        Some(crate::MonitorRules {
            group: udp_and_logging.then_some(31),
            rate: 100,
        }),
    );
    update.network.subnet6 = Some("fd77:13::/64".parse().unwrap());
    update.network.gateway6 = Some("fd77:13::1".parse().unwrap());
    update.attachment.address6 = Some("fd77:13::2".parse().unwrap());
    update.ports = vec![3128];
    for policy in [
        NetworkPolicy::Isolated,
        NetworkPolicy::FiremageOnly,
        NetworkPolicy::HostOnly {
            address: update.network.gateway,
            address6: update.network.gateway6,
        },
        NetworkPolicy::Unrestricted,
    ] {
        update.network.policy = policy;
        remember(&update).unwrap();
        {
            let mut all = states().lock().unwrap();
            let state = all.get_mut(id).unwrap();
            state.broker_ports = vec![19000];
            for family in [
                firemage_wire::AddressFamily::Ipv4,
                firemage_wire::AddressFamily::Ipv6,
            ] {
                for transport in [ServiceTransport::Tcp, ServiceTransport::Udp] {
                    if transport == ServiceTransport::Udp && !udp_and_logging {
                        continue;
                    }
                    let grant = ServiceConnectionGrant {
                        family,
                        transport,
                        socket_mark: 42,
                        gateway_port: 45000,
                        guest_port: 3000,
                    };
                    state
                        .grants
                        .insert(format!("{family:?}-{transport:?}"), grant);
                }
            }
        }
        let rendered = render(id, rules(&update)).unwrap() + &guard(&update).unwrap();
        let tap = crate::identifiers(id).unwrap().0;
        let rendered = rendered.replace(&format!("\"{tap}\""), "\"lo\"");
        let mut child = Command::new("unshare")
            .args(["--user", "--map-root-user", "--net", "nft", "-c", "-f", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(rendered.as_bytes())
            .unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(
            result.status.success(),
            "{}\n{rendered}",
            String::from_utf8_lossy(&result.stderr)
        );
        forget(id).unwrap();
    }
}

fn context(id: &str, monitor: Option<crate::MonitorRules>) -> RulesReplacement {
    RulesReplacement {
        routing: crate::RoutingContext::new(std::path::Path::new("/tmp"), 61822, 100).unwrap(),
        id: id.into(),
        network: NetworkSpec {
            subnet6: None,
            gateway6: None,
            name: "services".into(),
            subnet: Some("172.30.0.0/24".parse().unwrap()),
            gateway: Some("172.30.0.1".parse().unwrap()),
            policy: NetworkPolicy::Isolated,
        },
        attachment: NetworkAttachment {
            address6: None,
            network: "services".into(),
            address: Some("172.30.0.2".parse().unwrap()),
            mac: Some("02:00:00:00:00:02".into()),
        },
        ports: Vec::new(),
        monitor,
    }
}
fn rules(update: &RulesReplacement) -> String {
    let (tap, table) = crate::identifiers(&update.id).unwrap();
    crate::rules_monitored(
        &tap,
        &table,
        &update.network,
        &update.attachment,
        &update.ports,
        update.monitor,
    )
    .unwrap()
}
#[test]
fn return_grants_follow_mac_drop_and_pin_both_transport_ports() {
    let id = "11111111-2222-4333-8444-999999999991";
    let update = context(
        id,
        Some(crate::MonitorRules {
            group: Some(31),
            rate: 100,
        }),
    );
    remember(&update).unwrap();
    states().lock().unwrap().get_mut(id).unwrap().grants.insert(
        "lease".into(),
        ServiceConnectionGrant {
            family: firemage_wire::AddressFamily::Ipv4,
            transport: ServiceTransport::Tcp,
            socket_mark: 0,
            gateway_port: 45000,
            guest_port: 3000,
        },
    );
    let rendered = render(id, rules(&update)).unwrap();
    let drop_rule = rendered
        .find("ether saddr != 02:00:00:00:00:02 counter drop")
        .unwrap();
    assert!(drop_rule < rendered.find("service-tcp-out").unwrap());
    assert!(rendered.contains("tcp . 45000 . 3000 timeout 30s"));
    assert!(rendered.contains("tcp . 3000 . 45000 timeout 30s"));
    assert!(rendered.contains("tcp flags & (syn | ack) != syn"));
    assert!(
        rendered.contains("set service_udp_active { type ipv4_addr; flags timeout; timeout 30s; }")
    );
    assert!(!rendered.contains("elements = {  }"));
    assert!(!rendered.contains("tcp sport 3000 accept"));
    forget(id).unwrap();
}
#[test]
fn policy_replacement_retains_grants_but_other_vms_are_unchanged() {
    let id = "11111111-2222-4333-8444-999999999992";
    let mut update = context(id, None);
    remember(&update).unwrap();
    states().lock().unwrap().get_mut(id).unwrap().grants.insert(
        "lease".into(),
        ServiceConnectionGrant {
            family: firemage_wire::AddressFamily::Ipv4,
            transport: ServiceTransport::Udp,
            socket_mark: 1234,
            gateway_port: 45001,
            guest_port: 5353,
        },
    );
    update.ports = vec![3128];
    update.network.policy = NetworkPolicy::FiremageOnly;
    remember(&update).unwrap();
    let rendered = render(id, rules(&update)).unwrap();
    let mut moved = update.clone();
    moved.attachment.address = Some("172.30.0.3".parse().unwrap());
    assert!(ensure_context(&moved).is_err());
    assert!(ensure_context(&update).is_ok());
    assert!(rendered.contains("udp . 45001 . 5353 timeout 30s"));
    assert!(rendered.contains("service_udp_active { type ipv4_addr; flags timeout; timeout 30s; elements = { 172.30.0.2 timeout 30s }"));
    assert!(rendered.contains("meta l4proto udp ip frag-off & 0x1fff != 0"));
    assert!(rendered.contains("meta l4proto udp ip frag-off & 0x3fff != 0"));
    let fallback = guard(&update).unwrap();
    assert!(fallback.contains("socket mark 1234 accept"));
    assert!(
        fallback
            .contains("ip saddr 172.30.0.2 ip daddr 172.30.0.1 meta l4proto udp goto denied_out")
    );
    let fallback = crate::udp_guard::rules(&update, &[], &[]).unwrap();
    assert!(fallback.contains("meta l4proto udp goto denied_out"));
    update.network.policy = NetworkPolicy::HostOnly {
        address6: None,
        address: Some("172.30.0.9".parse().unwrap()),
    };
    assert!(
        crate::udp_guard::rules(&update, &[], &[])
            .unwrap()
            .contains("meta l4proto udp goto denied_out")
    );
    update.network.policy = NetworkPolicy::HostOnly {
        address6: None,
        address: update.network.gateway,
    };
    assert!(
        !crate::udp_guard::rules(&update, &[], &[])
            .unwrap()
            .contains("meta l4proto udp goto denied_out")
    );
    assert!(rendered.contains("tcp dport { 3128 }"));
    let other = context("11111111-2222-4333-8444-999999999993", None);
    let unchanged = rules(&other);
    assert_eq!(render(&other.id, unchanged.clone()).unwrap(), unchanged);
    forget(id).unwrap();
}

#[test]
fn monitoring_replacements_keep_service_grants_and_bank_each_counter_interval() {
    let id = "11111111-2222-4333-8444-999999999995";
    let mut update = context(
        id,
        Some(crate::MonitorRules {
            group: Some(31),
            rate: 100,
        }),
    );
    remember(&update).unwrap();
    states().lock().unwrap().get_mut(id).unwrap().grants.insert(
        "lease".into(),
        ServiceConnectionGrant {
            family: firemage_wire::AddressFamily::Ipv4,
            transport: ServiceTransport::Tcp,
            socket_mark: 0,
            gateway_port: 45000,
            guest_port: 8080,
        },
    );
    bank_counters(
        id,
        [(
            "denied".into(),
            crate::Counter {
                packets: 3,
                bytes: 30,
            },
        )]
        .into(),
    )
    .unwrap();
    update.monitor = None;
    remember(&update).unwrap();
    assert!(!is_monitored(id).unwrap());
    assert!(
        render(id, rules(&update))
            .unwrap()
            .contains("tcp . 45000 . 8080 timeout 30s")
    );
    update.monitor = Some(crate::MonitorRules {
        group: Some(32),
        rate: 100,
    });
    remember(&update).unwrap();
    bank_counters(
        id,
        [(
            "denied".into(),
            crate::Counter {
                packets: 2,
                bytes: 20,
            },
        )]
        .into(),
    )
    .unwrap();
    assert_eq!(
        counter_offset(id).unwrap()["denied"],
        crate::Counter {
            packets: 5,
            bytes: 50
        }
    );
    assert!(
        render(id, rules(&update))
            .unwrap()
            .contains("tcp . 45000 . 8080 timeout 30s")
    );
    forget(id).unwrap();
    assert!(counter_offset(id).unwrap().is_empty());
}

#[test]
fn ipv6_lease_guards_keep_family_identity_and_current_quote_authority() {
    let id = "11111111-2222-4333-8444-999999999996";
    let mut update = context(
        id,
        Some(crate::MonitorRules {
            group: Some(34),
            rate: 100,
        }),
    );
    update.network.subnet6 = Some("fd12::/64".parse().unwrap());
    update.network.gateway6 = Some("fd12::1".parse().unwrap());
    update.attachment.address6 = Some("fd12::2".parse().unwrap());
    remember(&update).unwrap();
    let grant = ServiceConnectionGrant {
        family: firemage_wire::AddressFamily::Ipv6,
        transport: ServiceTransport::Udp,
        socket_mark: 42,
        gateway_port: 45001,
        guest_port: 5353,
    };
    states()
        .lock()
        .unwrap()
        .get_mut(id)
        .unwrap()
        .grants
        .insert("v6".into(), grant);
    let rendered = render(id, rules(&update)).unwrap();
    assert!(rendered.contains("set service_in6"));
    assert!(
        rendered.contains("ip6 saddr @service_udp_active6 ip6 daddr fd12::1 exthdr frag exists")
    );
    assert!(
        !rendered
            .contains("service_udp_active { type ipv4_addr; flags timeout; timeout 30s; elements")
    );
    let guards = guard(&update).unwrap();
    assert!(guards.contains("tproxy ip6 to [fd12::1]:45001 socket mark 42 accept"));
    assert!(guards.contains("ct state related ct original ip6 saddr fd12::2"));
    assert!(guards.contains("hook output"));
    assert!(guards.contains("hook forward"));
    assert!(guards.contains("@leases6"));
    assert!(guards.contains("fm:inet:in"));
    states().lock().unwrap().get_mut(id).unwrap().grants.clear();
    let revoked = guard(&update).unwrap();
    assert!(!revoked.contains("socket mark 42"));
    assert!(!revoked.contains("proto-src 5353"));
    forget(id).unwrap();
}

#[test]
fn isolated_brokers_open_only_exact_ports_in_both_families() {
    let id = "11111111-2222-4333-8444-999999999997";
    let mut update = context(id, None);
    update.network.subnet6 = Some("fd12::/64".parse().unwrap());
    update.network.gateway6 = Some("fd12::1".parse().unwrap());
    update.attachment.address6 = Some("fd12::2".parse().unwrap());
    remember(&update).unwrap();
    states().lock().unwrap().get_mut(id).unwrap().broker_ports = vec![41000];
    let rendered = render(id, rules(&update)).unwrap();
    for tuple in [
        "ip saddr 172.30.0.2 ip daddr 172.30.0.1",
        "ip6 saddr fd12::2 ip6 daddr fd12::1",
    ] {
        assert!(rendered.contains(&format!("{tuple} tcp dport {{ 41000 }} accept")));
    }
    let guard = guard(&update).unwrap();
    assert!(guard.contains("tcp dport { 41000 } return"));
    assert!(!rendered.contains("tcp dport { 3128 }"));
    forget(id).unwrap();
}

#[test]
fn socks_udp_initial_grant_is_one_guest_and_relay_then_narrows_to_client_port() {
    let id = "11111111-2222-4333-8444-999999999971";
    let update = context(id, None);
    remember(&update).unwrap();
    let mut grant = ServiceConnectionGrant {
        family: firemage_wire::AddressFamily::Ipv4,
        transport: ServiceTransport::Udp,
        gateway_port: 40000,
        guest_port: 0,
        socket_mark: 77,
    };
    states()
        .lock()
        .unwrap()
        .get_mut(id)
        .unwrap()
        .grants
        .insert("socks".into(), grant);
    let admission = render(id, rules(&update)).unwrap() + &guard(&update).unwrap();
    let identity = update.network.identity(&update.attachment).unwrap();
    let pair = identity.primary();
    let tuple = format!(
        "ip saddr {} ip daddr {} udp dport 40000",
        pair.guest(),
        pair.gateway()
    );
    assert!(admission.contains(&format!(
        "{tuple} tproxy ip to {}:40000 socket mark 77 accept",
        pair.gateway()
    )));
    assert!(!admission.contains("udp dport { 40000-"));
    grant.guest_port = 32000;
    states()
        .lock()
        .unwrap()
        .get_mut(id)
        .unwrap()
        .grants
        .insert("socks".into(), grant);
    let pinned = render(id, rules(&update)).unwrap() + &guard(&update).unwrap();
    assert!(!pinned.contains("socks-udp-admit"));
    assert!(pinned.contains("udp sport 32000 udp dport 40000 tproxy"));
    states().lock().unwrap().get_mut(id).unwrap().grants.clear();
    let revoked = render(id, rules(&update)).unwrap() + &guard(&update).unwrap();
    assert!(!revoked.contains("40000"));
    forget(id).unwrap();
}

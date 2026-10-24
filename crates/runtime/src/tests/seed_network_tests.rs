use firemage_wire::{NetworkAttachment, NetworkSetup, NetworkSpec};
use serde_json::json;

#[test]
fn ipv4_seed_normalizes_allocation_route_without_changing_guest_address() {
    for subnet in ["10.0.0.0/24", "10.0.0.17/24"] {
        let network: NetworkSpec = serde_json::from_value(json!({
            "name":"v4", "subnet":subnet, "gateway":"10.0.0.1"
        }))
        .unwrap();
        let attachment: NetworkAttachment = serde_json::from_value(json!({
            "network":"v4", "address":"10.0.0.2", "mac":"02:00:00:00:00:02"
        }))
        .unwrap();
        network.ensure_attachable(&attachment).unwrap();
        let files = super::files(
            &network,
            &attachment,
            None,
            firemage_wire::SEEDED_GUEST_AGENT_PATH,
        )
        .unwrap();
        let script = &files[0].content;
        assert!(script.contains("ip addr add 10.0.0.2/24 dev eth0\n"));
        let routes: Vec<_> = script
            .lines()
            .filter(|line| line.starts_with("ip route"))
            .collect();
        assert_eq!(
            routes,
            [
                "ip route replace 10.0.0.1/32 dev eth0",
                "ip route replace 10.0.0.0/24 via 10.0.0.1 dev eth0",
                "ip route replace default via 10.0.0.1 dev eth0",
            ],
            "subnet {subnet}"
        );
    }
}

#[test]
fn ipv6_seed_consumes_resolved_tap_mac_and_has_no_ipv4_bootstrap() {
    let network: NetworkSpec =
        serde_json::from_value(json!({"name":"v6","subnet6":"fd77::/64","gateway6":"fd77::1"}))
            .unwrap();
    let attachment: NetworkAttachment = serde_json::from_value(
        json!({"network":"v6","address6":"fd77::2","mac":"02:00:00:00:00:02"}),
    )
    .unwrap();
    assert!(
        super::files(
            &network,
            &attachment,
            None,
            firemage_wire::SEEDED_GUEST_AGENT_PATH
        )
        .is_err()
    );
    let files = super::files(
        &network,
        &attachment,
        Some("02:aa:bb:cc:dd:ee"),
        firemage_wire::SEEDED_GUEST_AGENT_PATH,
    )
    .unwrap();
    let setup: NetworkSetup = serde_json::from_str(
        &files
            .iter()
            .find(|file| file.path.ends_with("network.json"))
            .unwrap()
            .content,
    )
    .unwrap();
    assert_eq!(setup.gateway_mac, "02:aa:bb:cc:dd:ee");
    assert_eq!(setup.addresses.len(), 1);
    assert_eq!(setup.addresses[0].prefix, 128);
    let script = &files
        .iter()
        .find(|file| file.path.ends_with("network.sh"))
        .unwrap()
        .content;
    assert!(script.starts_with("set -eu\n"));
    assert!(script.contains("--network-setup"));
    assert!(!script.contains("ip addr") && !script.contains("|| true"));
}

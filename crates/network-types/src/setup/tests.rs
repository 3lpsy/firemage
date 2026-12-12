use super::*;

fn setup(guest: &str, gateway: &str, prefix: u8) -> NetworkSetup {
    NetworkSetup {
        interface: "eth0".into(),
        gateway_mac: "02:01:02:03:04:05".into(),
        addresses: vec![SetupAddress {
            guest: guest.parse().unwrap(),
            gateway: gateway.parse().unwrap(),
            prefix,
        }],
    }
}

#[test]
fn setup_rejects_invalid_subnets_and_family_pairs() {
    for (guest, gateway, prefix) in [
        ("10.0.0.2", "10.0.1.1", 24),
        ("10.0.0.0", "10.0.0.1", 24),
        ("10.0.0.2", "10.0.0.255", 24),
        ("127.0.0.2", "127.0.0.1", 24),
        ("169.254.0.2", "169.254.0.1", 24),
        ("10.0.0.2", "fd70::1", 24),
        ("fd70::2", "fd70::1", 64),
        ("::ffff:10.0.0.2", "::ffff:10.0.0.1", 128),
    ] {
        assert!(
            setup(guest, gateway, prefix).ensure_valid().is_err(),
            "{guest}/{prefix} via {gateway}"
        );
    }
    assert!(setup("10.0.0.2", "10.0.0.1", 24).ensure_valid().is_ok());
    assert!(setup("fd70::2", "fd70::1", 128).ensure_valid().is_ok());
}

#[test]
fn setup_rejects_non_eth0_duplicate_family_and_nonunicast_mac() {
    let mut config = setup("fd70::2", "fd70::1", 128);
    config.interface = "lo".into();
    assert!(config.ensure_valid().is_err());
    config.interface = "eth0".into();
    config.addresses.push(config.addresses[0].clone());
    assert!(config.ensure_valid().is_err());
    config.addresses.pop();
    for mac in ["ff:ff:ff:ff:ff:ff", "00:00:00:00:00:00", "02:1:02:03:04:05"] {
        config.gateway_mac = mac.into();
        assert!(config.ensure_valid().is_err());
    }
}

use firemage_config::{Config, Server};

#[test]
fn network_monitoring_knobs_default_merge_and_validate() {
    let defaults = Server::default();
    assert_eq!(defaults.network_max_rows(), 256_000);
    assert_eq!(defaults.network_pcap_max_bytes(), 256 * 1024 * 1024);
    assert!(!defaults.network_pcap_full());
    defaults.validate().unwrap();
    let file: Config = toml::from_str(
        "[server]\nnetwork_max_rows=5000\nnetwork_pcap_max_bytes=2097152\nnetwork_pcap_full=true",
    )
    .unwrap();
    let resolved = Server::default().merge(file.server);
    assert_eq!(resolved.network_max_rows(), 5000);
    assert_eq!(resolved.network_pcap_max_bytes(), 2 * 1024 * 1024);
    assert!(resolved.network_pcap_full());
    resolved.validate().unwrap();
    for (rows, bytes) in [(999, 1024 * 1024), (10_000_001, 1024 * 1024), (5000, 1024)] {
        let bad = Server {
            network_max_rows: Some(rows),
            network_pcap_max_bytes: Some(bytes),
            ..Default::default()
        };
        assert!(bad.validate().is_err(), "{rows} {bytes}");
    }
}

#[test]
fn outbound_private_hosts_accept_names_ips_and_anchored_globs() {
    let config = |host: &str| Server {
        outbound_private_hosts: Some(vec![host.into()]),
        ..Default::default()
    };
    for host in [
        "storage.example.internal",
        "*.example.internal",
        "api-*.example.internal",
        "10.0.0.5",
        "fd00::1",
    ] {
        config(host).validate().unwrap();
    }
    for host in [
        "*",
        "*.*",
        "example.*",
        "*internal",
        "",
        "host:8080",
        "example.internal.",
        "a..b",
        "-a.example",
    ] {
        let error = config(host).validate().unwrap_err().to_string();
        assert!(error.contains(&format!("{host:?}")), "{error}");
    }
}

#[test]
fn managed_routing_defaults_merge_and_reject_reserved_settings() {
    let defaults = Server::default();
    assert_eq!(
        (
            defaults.network_route_table(),
            defaults.network_rule_priority()
        ),
        (61822, 100)
    );
    let file: Config =
        toml::from_str("[server]\nnetwork_route_table=61001\nnetwork_rule_priority=90").unwrap();
    let resolved = Server {
        network_rule_priority: Some(80),
        ..Default::default()
    }
    .merge(file.server);
    assert_eq!(
        (
            resolved.network_route_table(),
            resolved.network_rule_priority()
        ),
        (61001, 80)
    );
    resolved.validate().unwrap();
    for table in [0, 253, 254, 255] {
        assert!(
            Server {
                network_route_table: Some(table),
                ..Default::default()
            }
            .validate()
            .is_err()
        );
    }
    for priority in [0, 32766, u32::MAX] {
        assert!(
            Server {
                network_rule_priority: Some(priority),
                ..Default::default()
            }
            .validate()
            .is_err()
        );
    }
}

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

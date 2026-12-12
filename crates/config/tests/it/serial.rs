use firemage_config::{Config, Server};

#[test]
fn serial_cap_defaults_merges_and_validates() {
    let defaults = Server::default();
    assert_eq!(defaults.serial_max_bytes(), 32 * 1024 * 1024);
    defaults.validate().unwrap();
    let file: Config = toml::from_str("[server]\nserial_max_bytes=2097152").unwrap();
    let resolved = Server::default().merge(file.server);
    assert_eq!(resolved.serial_max_bytes(), 2 * 1024 * 1024);
    resolved.validate().unwrap();
    for bytes in [0, 1024, 1024 * 1024 - 1, 65 * 1024 * 1024 * 1024] {
        let bad = Server {
            serial_max_bytes: Some(bytes),
            ..Default::default()
        };
        assert!(bad.validate().is_err(), "{bytes}");
    }
}

#[test]
fn serial_segment_count_defaults_merges_and_validates() {
    assert_eq!(Server::default().serial_max_segments(), 8);
    let file: Config = toml::from_str("[server]\nserial_max_segments=2").unwrap();
    let resolved = Server::default().merge(file.server);
    assert_eq!(resolved.serial_max_segments(), 2);
    resolved.validate().unwrap();
    for segments in [0, 1025] {
        let bad = Server {
            serial_max_segments: Some(segments),
            ..Default::default()
        };
        assert!(bad.validate().is_err(), "{segments}");
    }
}

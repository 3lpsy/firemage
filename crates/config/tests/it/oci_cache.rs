use firemage_config::{Config, Server};

#[test]
fn oci_cache_cap_defaults_merges_and_validates() {
    let defaults = Server::default();
    assert_eq!(defaults.oci_cache_max_bytes(), 32 * 1024 * 1024 * 1024);
    defaults.validate().unwrap();
    let file: Config = toml::from_str("[server]\noci_cache_max_bytes=0").unwrap();
    let resolved = Server::default().merge(file.server);
    assert_eq!(resolved.oci_cache_max_bytes(), 0);
    resolved.validate().unwrap();
    let too_large = Server {
        oci_cache_max_bytes: Some(16 * 1024 * 1024 * 1024 * 1024 + 1),
        ..Default::default()
    };
    assert!(too_large.validate().is_err());
}

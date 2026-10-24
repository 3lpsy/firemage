use super::OidcHttp;

#[test]
fn api_proxy_requires_explicit_oidc_migration_and_never_sets_its_route() {
    let proxy: firemage_wire::UpstreamProxy = serde_json::from_value(serde_json::json!({
        "url":"http://127.0.0.1:3128", "dns":"server"
    }))
    .unwrap();
    let mut config = firemage_config::Client {
        upstream: Some(proxy.clone()),
        ..Default::default()
    };
    assert!(
        OidcHttp::new(&config)
            .err()
            .unwrap()
            .to_string()
            .contains("choose client_oidc explicitly")
    );
    config.client_oidc = Some(Default::default());
    let direct = OidcHttp::new(&config).unwrap();
    assert!(direct.policy.proxy.is_none());
    assert!(direct.ca.is_none());
    config.client_oidc = Some(firemage_config::ClientOidc {
        proxy: Some(proxy),
        ca_cert: None,
    });
    assert!(OidcHttp::new(&config).unwrap().policy.require_proxy);
}

use firemage_config::{Config, ConfigEdit, ManagedConfig, Server, TracingSettings};

#[test]
fn tracing_is_runtime_only_and_disabled_values_do_not_open_credentials() {
    let server = Server::default();
    assert!(!server.telemetry().tracing.enabled);
    let mut settings = TracingSettings {
        endpoint: "not a URL".into(),
        headers_file: Some("/does/not/exist".into()),
        sample_rate: f64::NAN,
        ..Default::default()
    };
    settings.validate().unwrap();
    settings.enabled = true;
    assert!(settings.validate().unwrap_err().contains("endpoint"));
    for endpoint in [
        "http://example.invalid/traces",
        "https://user:secret@example.invalid/traces",
        "https://example.invalid/traces?token=secret",
    ] {
        settings.endpoint = endpoint.into();
        assert!(settings.validate().is_err());
    }
    settings.endpoint = "https://example.invalid/api/default/v1/traces".into();
    for rate in [f64::NAN, f64::INFINITY, -0.1, 1.1] {
        settings.sample_rate = rate;
        assert!(settings.validate().unwrap_err().contains("sample_rate"));
    }
    settings.sample_rate = 0.0;
    settings.validate().unwrap();
}

#[test]
fn tracing_configuration_is_host_owned_and_not_editable_through_management() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[server]\n").unwrap();
    let managed = ManagedConfig::new(Some(path), Server::default(), Server::default());
    let view = managed.view().unwrap();
    let error = managed.edit(ConfigEdit {
        toml: "[server.telemetry.tracing]\nenabled=true\nendpoint='https://example.invalid/api/default/v1/traces'\n".into(),
        revision: view.revision, keep_host_managed: false,
    }, false).unwrap_err();
    assert!(error.to_string().contains("host-managed"));
    let parsed: Config = toml::from_str("[server.telemetry.tracing]\nenabled=false\n").unwrap();
    assert!(!parsed.server.telemetry().tracing.enabled);
    assert!(toml::from_str::<Config>("[server.telemetry.tracing]\nenabeld=true\n").is_err());
}

#[test]
fn single_tracing_keys_lay_over_the_table_key_by_key() {
    let parsed: Config = toml::from_str(
        "[server.telemetry.tracing]\nenabled=false\nsample_rate=0.5\nservice_name='host-a'\n",
    )
    .unwrap();
    let flags = Server {
        tracing_overrides: firemage_config::TracingOverrides {
            enabled: Some(true),
            endpoint: Some("https://collector.example/v1/traces".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let tracing = flags.merge(parsed.server).telemetry().tracing;
    assert!(tracing.enabled);
    assert_eq!(tracing.endpoint, "https://collector.example/v1/traces");
    // Keys the overrides leave alone keep the table's values.
    assert_eq!(tracing.sample_rate, 0.5);
    assert_eq!(tracing.service_name, "host-a");
    tracing.validate().unwrap();
}

use firemage_config::{ConfigEdit, ManagedConfig, Server};

fn key(byte: u8) -> String {
    // Test keys are public bytes only; no production trust root is generated here.
    match byte {
        1 => "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=".into(),
        _ => "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=".into(),
    }
}
#[test]
fn updater_key_cannot_be_changed_removed_or_masked_by_api() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let original = format!("[server.updater]\npublic_key='{}'\nenabled=true\n", key(1));
    std::fs::write(&path, &original).unwrap();
    let overrides = Server {
        updater: Some(firemage_config::Updater {
            public_key: Some(key(2)),
            ..Default::default()
        }),
        ..Default::default()
    };
    let startup = overrides
        .clone()
        .merge(firemage_config::read(&path, true).unwrap().server);
    let managed = ManagedConfig::new(Some(path), overrides, startup);
    let view = managed.view().unwrap();
    for draft in [
        original.replace(&key(1), &key(2)),
        "[server]\n".into(),
        "[server.updater]\nenabled=false\n".into(),
    ] {
        assert!(
            managed
                .edit(
                    ConfigEdit {
                        toml: draft,
                        revision: view.revision.clone(),
                        keep_host_managed: false,
                    },
                    false
                )
                .unwrap_err()
                .to_string()
                .contains("host-managed")
        );
    }
    managed
        .edit(
            ConfigEdit {
                toml: original.replace("enabled=true", "enabled=false"),
                revision: view.revision,
                keep_host_managed: false,
            },
            false,
        )
        .unwrap();
}
#[test]
fn updater_defaults_are_explicit_https_and_direct() {
    let config = firemage_config::Updater::default();
    config.validate().unwrap();
    assert_eq!(
        config.manifest_url,
        "https://github.com/3lpsy/firemage/releases/latest/download/update.json"
    );
    assert!(config.outbound.owner.is_none());
}

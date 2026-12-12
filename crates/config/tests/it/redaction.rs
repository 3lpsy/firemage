//! Secret values never reach error text or Debug output.

const SENTINEL: &str = "sentinel-0123456789abcdef";

#[test]
fn malformed_configuration_errors_never_quote_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    for text in [
        format!("[server]\noidc_client_secret = {SENTINEL}\n"),
        format!("[server]\nsession_ttl = \"{SENTINEL}\"\n"),
        format!("[client]\nbogus = \"{SENTINEL}\"\n"),
        format!("[client.profiles.build]\nbogus = \"{SENTINEL}\"\n"),
    ] {
        std::fs::write(&path, text).unwrap();
        let error = firemage_config::read(&path, true).unwrap_err();
        for printed in [format!("{error:#}"), format!("{error:?}")] {
            assert!(printed.contains("line "), "{printed}");
            assert!(!printed.contains(SENTINEL), "{printed}");
        }
    }
}

#[test]
fn secret_settings_never_print() {
    let text = format!(
        "[server]\noidc_issuer = 'https://login.example.test'\noidc_client_id = 'c'\n\
         oidc_client_secret = '{SENTINEL}'\n[client]\nauthtoken = '{SENTINEL}'\napitoken = '{SENTINEL}'\n"
    );
    let config: firemage_config::Config = toml::from_str(&text).unwrap();
    for printed in [
        format!("{config:?}"),
        format!("{:?}", config.server),
        format!("{:?}", config.client),
    ] {
        assert!(!printed.contains(SENTINEL), "{printed}");
    }
    let secret = config.server.oidc_client_secret.as_ref().unwrap();
    assert_eq!(secret.expose(), SENTINEL);

    let profiles: firemage_config::Config = toml::from_str(&format!(
        "[client]\ndefault='build'\n[client.profiles.build]\nauthtoken='{SENTINEL}'\napitoken='{SENTINEL}'\n"
    )).unwrap();
    assert!(!format!("{profiles:?}").contains(SENTINEL));
}

#[test]
fn managed_views_hide_proxy_credentials_and_preserve_them_on_save() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    let text = format!(
        "[server.egress_upstream]\nurl='http://proxy.example.test:3128'\nusername='{SENTINEL}'\npassword={{secret='proxy-password'}}\n"
    );
    std::fs::write(&path, &text).unwrap();
    let server = firemage_config::read(&path, true).unwrap().server;
    let config =
        firemage_config::ManagedConfig::new(Some(path.clone()), Default::default(), server);
    let view = config.view().unwrap();
    assert!(!serde_json::to_string(&view).unwrap().contains(SENTINEL));
    config
        .edit(
            firemage_config::ConfigEdit {
                toml: view.toml,
                revision: view.revision,
                keep_host_managed: false,
            },
            true,
        )
        .unwrap();
    assert!(std::fs::read_to_string(path).unwrap().contains(SENTINEL));
}

#[test]
fn managed_views_hide_named_profile_keys_and_refuse_profile_changes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    let text = format!(
        "[client]\ndefault='build'\n[client.profiles.build]\nurl='https://build.example.test'\nusername='{SENTINEL}'\napitoken='{SENTINEL}'\n"
    );
    std::fs::write(&path, &text).unwrap();
    let server = firemage_config::read(&path, true).unwrap().server;
    let managed =
        firemage_config::ManagedConfig::new(Some(path.clone()), Default::default(), server);
    let view = managed.view().unwrap();
    assert!(!view.toml.contains(SENTINEL));
    assert!(!serde_json::to_string(&view).unwrap().contains(SENTINEL));
    managed
        .edit(
            firemage_config::ConfigEdit {
                toml: view.toml,
                revision: view.revision,
                keep_host_managed: false,
            },
            true,
        )
        .unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains(SENTINEL));
    let view = managed.view().unwrap();
    let changed = view
        .toml
        .replace("https://build.example.test", "https://other.example.test");
    assert!(
        managed
            .edit(
                firemage_config::ConfigEdit {
                    toml: changed,
                    revision: view.revision,
                    keep_host_managed: false,
                },
                true
            )
            .is_err()
    );
    assert!(
        !std::fs::read_to_string(path)
            .unwrap()
            .contains("other.example.test")
    );
}

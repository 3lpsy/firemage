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
}

#[derive(clap::Parser)]
struct Options {
    #[command(flatten)]
    server: firemage_config::Server,
    #[command(flatten)]
    client: firemage_config::Client,
}

#[derive(clap::Parser)]
struct MigrationOptions {
    #[command(flatten)]
    legacy: firemage_config::LegacyOutbound,
}

/// clap echoes rejected values (`invalid value '<value>'`) and prints env values in `--help`.
#[test]
fn rejected_upstream_arguments_are_never_echoed() {
    use clap::{CommandFactory, Parser};
    let literal = format!(
        "url = 'http://proxy.example.test:3128'\nusername = '{SENTINEL}'\npassword = '{SENTINEL}'"
    );
    let embedded = format!("url = 'http://user:{SENTINEL}@proxy.example.test:3128'");
    for flag in ["--egress-upstream", "--upstream"] {
        for value in [&literal, &embedded] {
            let arguments = ["firemage", flag, value.as_str()];
            let error = if flag == "--egress-upstream" {
                MigrationOptions::try_parse_from(arguments).err()
            } else {
                Options::try_parse_from(arguments).err()
            }
            .unwrap_or_else(|| panic!("{flag} accepted an invalid proxy"));
            let printed = error.render().to_string();
            assert!(printed.contains("invalid value for"), "{printed}");
            assert!(!printed.contains(SENTINEL), "{printed}");
        }
    }
    let command = Options::command();
    let migration = MigrationOptions::command();
    for id in [
        "egress_upstream",
        "upstream",
        "client_oidc",
        "oidc_client_secret",
        "authtoken",
        "apitoken",
    ] {
        let arg = command
            .get_arguments()
            .chain(migration.get_arguments())
            .find(|arg| arg.get_id() == id)
            .unwrap();
        assert!(arg.is_hide_env_values_set(), "{id}");
    }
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
            },
            true,
        )
        .unwrap();
    assert!(std::fs::read_to_string(path).unwrap().contains(SENTINEL));
}

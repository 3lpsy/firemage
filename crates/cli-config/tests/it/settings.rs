use clap::Parser;
use firemage_config::Config;
use firemage_config::Server;

#[derive(Parser)]
struct Options {
    #[command(flatten)]
    server: firemage_cli_config::ServerArgs,
    #[command(flatten)]
    client: firemage_cli_config::ClientArgs,
}

#[test]
fn cli_overrides_environment_then_toml() {
    // Use a subprocess so environment changes cannot race other Rust tests.
    if std::env::var_os("FIREMAGE_PRECEDENCE_TEST").is_none() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("FIREMAGE_") {
                child.env_remove(name);
            }
        }
        let result = child
            .args([
                "--exact",
                "settings::cli_overrides_environment_then_toml",
                "--nocapture",
            ])
            .env("FIREMAGE_PRECEDENCE_TEST", "1")
            .env("FIREMAGE_LISTEN", "127.0.0.1:9001")
            .env("FIREMAGE_ASSET_MAX_BYTES", "2048")
            .env("FIREMAGE_NETWORK_ROUTE_TABLE", "61900")
            .env("FIREMAGE_NETWORK_RULE_PRIORITY", "90")
            .env("FIREMAGE_URL", "https://env.example.test")
            .env("FIREMAGE_AUTHTOKEN", "session-env-test")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let file: Config = toml::from_str(
        r#"
        [server]
        listen = "127.0.0.1:9000"
        session_ttl = 600
        asset_max_bytes = 1024
        network_route_table = 61901
        network_rule_priority = 80
        [client]
        url = "https://file.example.test"
        auth_token_path = "/tmp/test-token"
    "#,
    )
    .unwrap();
    let env = Options::try_parse_from(["firemage"]).unwrap();
    let server = env.server.into_settings().merge(file.server.clone());
    let client = env.client.into_settings().merge(file.client.clone());
    assert_eq!(server.listen.as_deref(), Some("127.0.0.1:9001"));
    assert_eq!(server.session_ttl().unwrap(), 600);
    assert_eq!(server.asset_max_bytes(), 2048);
    assert_eq!(server.network_route_table(), 61900);
    assert_eq!(server.network_rule_priority(), 90);
    assert_eq!(client.url.as_deref(), Some("https://env.example.test"));
    assert_eq!(
        client.auth_token_path.unwrap(),
        std::path::Path::new("/tmp/test-token")
    );
    assert_eq!(
        client
            .authtoken
            .as_ref()
            .map(|token| token.expose().as_str()),
        Some("session-env-test")
    );
    let cli = Options::try_parse_from([
        "firemage",
        "--listen",
        "127.0.0.1:9002",
        "--network-route-table",
        "61902",
        "--network-rule-priority",
        "70",
        "--asset-max-bytes",
        "4096",
        "--url",
        "https://cli.example.test",
        "--authtoken",
        "session-cli-test",
    ])
    .unwrap();
    let server = cli.server.into_settings();
    assert_eq!(server.asset_max_bytes(), 4096);
    assert_eq!(server.network_route_table(), 61902);
    assert_eq!(server.network_rule_priority(), 70);
    assert_eq!(
        server.merge(file.server).listen.as_deref(),
        Some("127.0.0.1:9002")
    );
    let client = cli.client.into_settings().merge(file.client);
    assert_eq!(client.url.as_deref(), Some("https://cli.example.test"));
    assert_eq!(
        client
            .authtoken
            .as_ref()
            .map(|token| token.expose().as_str()),
        Some("session-cli-test")
    );
    let serialized = toml::to_string(&client).unwrap();
    assert!(!serialized.contains("session-cli-test"));
    assert!(!serialized.contains("authtoken"));
}

#[test]
fn custom_oidc_ca_is_configurable_and_requires_an_issuer() {
    let file: Config = toml::from_str("[server]\noidc_issuer='https://identity.example.test'\noidc_client_id='firemage'\noidc_ca_cert='/etc/identity-ca.pem'").unwrap();
    let cli =
        Options::try_parse_from(["firemage", "--oidc-ca-cert", "/etc/override-ca.pem"]).unwrap();
    let resolved = cli.server.into_settings().merge(file.server);
    resolved.validate().unwrap();
    assert_eq!(resolved.oidc_ca_cert, Some("/etc/override-ca.pem".into()));
    assert!(
        Server {
            oidc_ca_cert: Some("/etc/identity-ca.pem".into()),
            ..Default::default()
        }
        .validate()
        .is_err()
    );
}

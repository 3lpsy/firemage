const SENTINEL: &str = "sentinel-0123456789abcdef";

#[derive(clap::Parser)]
struct Options {
    #[command(flatten)]
    server: firemage_cli_config::ServerArgs,
    #[command(flatten)]
    client: firemage_cli_config::ClientArgs,
}

#[derive(clap::Parser)]
struct MigrationOptions {
    #[command(flatten)]
    legacy: firemage_cli_config::LegacyOutbound,
}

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

use clap::Parser;
use firemage_config::Config;

#[derive(Parser)]
struct Options {
    #[command(flatten)]
    server: firemage_cli_config::ServerArgs,
}

#[test]
fn socket_options_follow_cli_environment_toml_precedence() {
    if std::env::var_os("FIREMAGE_SOCKET_PRECEDENCE_TEST").is_none() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("FIREMAGE_") {
                child.env_remove(name);
            }
        }
        let output = child
            .args([
                "--exact",
                "socket::socket_options_follow_cli_environment_toml_precedence",
            ])
            .env("FIREMAGE_SOCKET_PRECEDENCE_TEST", "1")
            .env("FIREMAGE_UNIX_SOCKET", "/run/firemage/env.sock")
            .env("FIREMAGE_UNIX_SOCKET_MODE", "0660")
            .env("FIREMAGE_UNIX_SOCKET_GID", "2001")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let file: Config = toml::from_str("[server]\nunix_socket='/run/firemage/file.sock'\nunix_socket_mode='0600'\nunix_socket_gid=2000").unwrap();
    let env = Options::try_parse_from(["firemage"])
        .unwrap()
        .server
        .into_settings()
        .merge(file.server.clone());
    env.validate().unwrap();
    assert_eq!(
        env.unix_socket.unwrap().to_str(),
        Some("/run/firemage/env.sock")
    );
    assert_eq!(env.unix_socket_mode.as_deref(), Some("0660"));
    assert_eq!(env.unix_socket_gid, Some(2001));
    let cli = Options::try_parse_from([
        "firemage",
        "--unix-socket",
        "/run/firemage/cli.sock",
        "--unix-socket-mode",
        "0600",
        "--unix-socket-gid",
        "2002",
    ])
    .unwrap()
    .server
    .into_settings()
    .merge(file.server);
    cli.validate().unwrap();
    assert_eq!(cli.unix_socket_mode().unwrap(), 0o600);
    assert_eq!(cli.unix_socket_gid, Some(2002));
    assert_eq!(
        cli.unix_socket.unwrap().to_str(),
        Some("/run/firemage/cli.sock")
    );
}

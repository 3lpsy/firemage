use firemage_config::{Config, Server};

#[test]
fn socket_permissions_require_explicit_group_and_safe_modes() {
    let default = Server::default();
    assert_eq!(default.unix_socket_mode().unwrap(), 0o600);
    for config in [
        "unix_socket_mode='0666'",
        "unix_socket_mode='0770'",
        "unix_socket_mode='0660'",
        "unix_socket_gid=4294967295",
    ] {
        let parsed: Config = toml::from_str(&format!(
            "[server]\nunix_socket='/run/firemage/api.sock'\n{config}"
        ))
        .unwrap();
        assert!(parsed.server.validate().is_err());
    }
    let orphaned: Config = toml::from_str("[server]\nunix_socket_gid=2000").unwrap();
    assert!(orphaned.server.validate().is_err());
    let valid: Config = toml::from_str("[server]\nunix_socket='/run/firemage/api.sock'\nunix_socket_mode='0660'\nunix_socket_gid=2000").unwrap();
    valid.server.validate().unwrap();
}

#[test]
fn ensure_listener_names_what_serve_binds() {
    use firemage_config::Listener;
    let parse = |text: &str| -> Server { toml::from_str::<Config>(text).unwrap().server };
    assert_eq!(
        Server::default().ensure_listener().unwrap(),
        Listener::Tcp {
            address: "127.0.0.1:9876".parse().unwrap(),
            is_tls: false
        }
    );
    let tls = parse("[server]\nlisten='0.0.0.0:443'\ntls_cert='/c.pem'\ntls_key='/k.pem'");
    assert!(matches!(
        tls.ensure_listener().unwrap(),
        Listener::Tcp { is_tls: true, .. }
    ));
    let unix = parse("[server]\nunix_socket='/run/firemage/api.sock'");
    assert_eq!(
        unix.ensure_listener().unwrap(),
        Listener::Unix("/run/firemage/api.sock".into())
    );
    for refused in [
        "[server]\nlisten='0.0.0.0:9876'",
        "[server]\ntls_cert='/c.pem'",
        "[server]\nunix_socket='/run/a.sock'\nlisten='127.0.0.1:1'",
        "[server]\nlisten='localhost:9876'",
    ] {
        let config = parse(refused);
        assert!(config.ensure_listener().is_err(), "{refused}");
        assert!(config.validate().is_err(), "{refused}");
    }
}

#[test]
fn socket_permissions_are_host_only_in_managed_configuration() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    std::fs::write(
        &path,
        "[server]\nunix_socket='/run/firemage/api.sock'\nunix_socket_mode='0600'",
    )
    .unwrap();
    let startup = firemage_config::read(&path, true).unwrap().server;
    let managed = firemage_config::ManagedConfig::new(Some(path), Server::default(), startup);
    let view = managed.view().unwrap();
    assert!(view.host_only.contains(&"unix_socket_mode".into()));
    assert!(view.host_only.contains(&"unix_socket_gid".into()));
    let edit = firemage_config::ConfigEdit {
        toml: view.toml.replace("0600", "0660") + "unix_socket_gid = 2000\n",
        revision: view.revision,
        keep_host_managed: false,
    };
    assert!(
        managed
            .edit(edit, true)
            .unwrap_err()
            .to_string()
            .contains("host-managed")
    );
}

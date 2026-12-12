use firemage_config::{ConfigEdit, ManagedConfig, Server};

#[test]
fn edits_preserve_secrets_overrides_and_require_restart_for_static_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let text = "[server]\nsession_ttl=600\nlisten='127.0.0.1:8000'\noidc_issuer='https://login.example.test'\noidc_client_id='test'\noidc_client_secret='secret-value'\n[client]\nauthtoken='session-secret'\nurl='https://app.example.test'\n";
    std::fs::write(&path, text).unwrap();
    let overrides = Server {
        listen: Some("127.0.0.1:9000".into()),
        ..Default::default()
    };
    let startup = overrides
        .clone()
        .merge(firemage_config::read(&path, true).unwrap().server);
    let managed = ManagedConfig::new(Some(path.clone()), overrides, startup);
    let before = managed.view().unwrap();
    assert!(!before.toml.contains("secret-value"));
    assert!(!before.toml.contains("session-secret"));
    assert_eq!(before.effective["oidc_client_secret"], "<redacted>");
    let edit = before
        .toml
        .replace("session_ttl = 600", "session_ttl = 900")
        .replace(
            "[server]",
            "[server]\npublic_url = 'https://app.example.test'",
        );
    let preview = managed
        .edit(
            ConfigEdit {
                toml: edit.clone(),
                revision: before.revision.clone(),
                keep_host_managed: false,
            },
            false,
        )
        .unwrap();
    assert_eq!(preview.revision, before.revision);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    let after = managed
        .edit(
            ConfigEdit {
                toml: edit,
                revision: before.revision.clone(),
                keep_host_managed: false,
            },
            true,
        )
        .unwrap();
    assert!(after.restart_required.contains(&"public_url".into()));
    assert!(!after.restart_required.contains(&"session_ttl".into()));
    assert_eq!(managed.snapshot().session_ttl().unwrap(), 900);
    assert_eq!(managed.snapshot().public_url, None);
    assert!(after.effective["public_url"].is_null());
    assert_eq!(
        after.effective_after_restart["public_url"],
        "https://app.example.test"
    );
    assert_eq!(after.effective["session_ttl"], 900);
    assert_eq!(after.effective["listen"], "127.0.0.1:9000");
    let stored = std::fs::read_to_string(&path).unwrap();
    assert!(stored.contains("secret-value") && stored.contains("session-secret"));
    assert!(
        managed
            .edit(
                ConfigEdit {
                    toml: after.toml,
                    revision: before.revision,
                    keep_host_managed: false,
                },
                true
            )
            .unwrap_err()
            .is::<firemage_config::RevisionConflict>()
    );
}

#[test]
fn invalid_or_external_changes_cannot_overwrite_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[server]\nsession_ttl=600").unwrap();
    let managed = ManagedConfig::new(
        Some(path.clone()),
        Server::default(),
        firemage_config::read(&path, true).unwrap().server,
    );
    let view = managed.view().unwrap();
    assert!(
        managed
            .edit(
                ConfigEdit {
                    toml: "[server]\nsession_ttl=1".into(),
                    revision: view.revision.clone(),
                    keep_host_managed: false,
                },
                true
            )
            .is_err()
    );
    assert_eq!(managed.snapshot().session_ttl().unwrap(), 600);
    std::fs::write(&path, "[server]\nsession_ttl=1200").unwrap();
    assert!(
        managed
            .edit(
                ConfigEdit {
                    toml: view.toml,
                    revision: view.revision,
                    keep_host_managed: false,
                },
                true
            )
            .is_err()
    );
    assert!(std::fs::read_to_string(path).unwrap().contains("1200"));
}

#[test]
fn concurrent_edits_have_one_winner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[server]\nsession_ttl=600").unwrap();
    let managed = std::sync::Arc::new(ManagedConfig::new(
        Some(path),
        Server::default(),
        Server::default(),
    ));
    let view = managed.view().unwrap();
    let workers: Vec<_> = [900, 1200]
        .into_iter()
        .map(|ttl| {
            let managed = managed.clone();
            let revision = view.revision.clone();
            std::thread::spawn(move || {
                managed
                    .edit(
                        ConfigEdit {
                            toml: format!("[server]\nsession_ttl={ttl}"),
                            revision,
                            keep_host_managed: false,
                        },
                        true,
                    )
                    .is_ok()
            })
        })
        .collect();
    assert_eq!(
        workers
            .into_iter()
            .filter_map(|worker| worker.join().ok())
            .filter(|success| *success)
            .count(),
        1
    );
}

#[test]
fn default_values_do_not_require_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[server]").unwrap();
    let managed = ManagedConfig::new(Some(path), Server::default(), Server::default());
    let view = managed.view().unwrap();
    assert!(view.restart_required.is_empty());
    assert_eq!(view.effective["session_ttl"], 86400);
    assert_eq!(view.effective["listen"], "127.0.0.1:9876");
    let updated = managed
        .edit(
            ConfigEdit {
                toml: "[server]\nlisten='127.0.0.1:9876'\nsession_ttl=86400\ndata_dir='data'"
                    .into(),
                revision: view.revision,
                keep_host_managed: false,
            },
            true,
        )
        .unwrap();
    assert!(updated.restart_required.is_empty());
}

#[test]
fn validation_does_not_create_config_directories_or_lock_files() {
    let directory = tempfile::tempdir().unwrap();
    let parent = directory.path().join("missing");
    let managed = ManagedConfig::new(
        Some(parent.join("config.toml")),
        Server::default(),
        Server::default(),
    );
    let before = managed.view().unwrap();
    managed
        .edit(
            ConfigEdit {
                toml: "[server]\nsession_ttl=600".into(),
                revision: before.revision,
                keep_host_managed: false,
            },
            false,
        )
        .unwrap();
    assert!(!parent.exists());
    assert_eq!(managed.snapshot().session_ttl().unwrap(), 86400);
}

#[test]
fn host_policy_edits_are_rejected_even_when_overridden() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let source = "[server]\nfirecracker='/usr/bin/firecracker'\nallow_trusted_vms=false\n";
    std::fs::write(&path, source).unwrap();
    let overrides = Server {
        firecracker: Some("/opt/firecracker".into()),
        ..Default::default()
    };
    let managed = ManagedConfig::new(
        Some(path.clone()),
        overrides.clone(),
        overrides.merge(firemage_config::read(&path, true).unwrap().server),
    );
    let view = managed.view().unwrap();
    for field in [
        "firecracker",
        "jailer",
        "allow_trusted_vms",
        "unix_socket",
        "extraction_isolation",
        "log_path",
    ] {
        assert!(view.host_only.contains(&field.to_owned()));
    }
    assert!(!view.host_only.contains(&"session_ttl".to_owned()));
    for change in [
        source.replace("/usr/bin/firecracker", "/bin/sh"),
        source.replace("allow_trusted_vms=false", "allow_trusted_vms=true"),
        source.replace("[server]", "[server]\nfirecracker_args=['--no-seccomp']"),
        source.replace("[server]", "[server]\nwebui_dir='/etc'"),
        source.replace("[server]", "[server]\nunix_socket='/run/other.sock'"),
        source.replace("[server]", "[server]\nextraction_isolation='none'"),
        source.replace("[server]", "[server]\nlog_path='/etc/shadow'"),
    ] {
        for save in [false, true] {
            let error = managed
                .edit(
                    ConfigEdit {
                        toml: change.clone(),
                        revision: view.revision.clone(),
                        keep_host_managed: false,
                    },
                    save,
                )
                .unwrap_err();
            assert!(error.to_string().contains("host-managed"), "{error}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        }
    }
}

#[test]
fn client_paths_remain_locked_while_oidc_settings_are_editable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let source = "[server]\noidc_issuer='https://login.example.test'\noidc_client_id='client'\noidc_client_secret='private-value'\n[client]\nauth_token_path='/var/lib/firemage/token'\n";
    std::fs::write(&path, source).unwrap();
    let managed = ManagedConfig::new(
        Some(path.clone()),
        Server::default(),
        firemage_config::read(&path, true).unwrap().server,
    );
    let view = managed.view().unwrap();
    let error = managed
        .edit(
            ConfigEdit {
                toml: view.toml.replace("/var/lib/firemage/token", "/etc/other"),
                revision: view.revision.clone(),
                keep_host_managed: false,
            },
            true,
        )
        .unwrap_err();
    assert!(error.to_string().contains("host-managed"), "{error}");
    assert!(!error.to_string().contains("private-value"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    managed
        .edit(
            ConfigEdit {
                toml: view.toml,
                revision: view.revision,
                keep_host_managed: false,
            },
            true,
        )
        .unwrap();
}

#[test]
fn unix_tunnel_grants_are_host_only_and_round_trip_through_toml() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    std::fs::write(&path, "[server]\n").unwrap();
    let config = ManagedConfig::new(Some(path.clone()), Server::default(), Server::default());
    let before = config.view().unwrap();
    let text = "[server]\n[[server.unix_tunnel_grants]]\nname='socket'\npath='/run/service'\nowners=['11111111-1111-4111-8111-111111111111']\nuid=1000\ngid=1000\npeer_uid=0\n";
    let parsed: firemage_config::Config = toml::from_str(text).unwrap();
    parsed.server.validate().unwrap();
    let round_trip: firemage_config::Config =
        toml::from_str(&toml::to_string(&parsed).unwrap()).unwrap();
    assert_eq!(
        round_trip.server.unix_tunnel_grants.unwrap()[0].name,
        "socket"
    );
    assert!(
        config
            .edit(
                ConfigEdit {
                    toml: text.into(),
                    revision: before.revision,
                    keep_host_managed: false,
                },
                true
            )
            .is_err()
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), "[server]\n");
}

#[test]
fn routing_configuration_is_host_only_and_retains_startup_until_restart() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("firemage.toml");
    std::fs::write(&path, "[server]\n").unwrap();
    let managed = ManagedConfig::new(Some(path.clone()), Server::default(), Server::default());
    let view = managed.view().unwrap();
    assert_eq!(view.effective["network_route_table"], 61822);
    assert_eq!(view.effective["network_rule_priority"], 100);
    for field in ["network_route_table", "network_rule_priority"] {
        assert!(view.host_only.contains(&field.to_string()));
    }
    assert!(
        managed
            .edit(
                ConfigEdit {
                    toml: "[server]\nnetwork_route_table=61901\nnetwork_rule_priority=90".into(),
                    revision: view.revision,
                    keep_host_managed: false,
                },
                true
            )
            .is_err()
    );
    std::fs::write(
        &path,
        "[server]\nnetwork_route_table=61901\nnetwork_rule_priority=90",
    )
    .unwrap();
    let view = managed.view().unwrap();
    assert_eq!(view.effective["network_route_table"], 61822);
    assert_eq!(view.effective_after_restart["network_route_table"], 61901);
    assert_eq!(view.effective_after_restart["network_rule_priority"], 90);
    for field in ["network_route_table", "network_rule_priority"] {
        assert!(view.restart_required.contains(&field.to_string()));
    }
    let pinned = Server {
        network_route_table: Some(61901),
        network_rule_priority: Some(90),
        ..Default::default()
    }
    .pinned_to(directory.path());
    let saved: firemage_config::Config = toml::from_str(
        &toml::to_string(&firemage_config::Config {
            server: pinned,
            ..Default::default()
        })
        .unwrap(),
    )
    .unwrap();
    assert_eq!(saved.server.network_route_table(), 61901);
    assert_eq!(saved.server.network_rule_priority(), 90);
}

#[test]
fn all_server_fields_are_classified_and_masked_invalid_edits_are_rejected() {
    let managed = ManagedConfig::new(None, Server::default(), Server::default());
    let view = managed.view().unwrap();
    let fields = serde_json::to_value(Server::default()).unwrap();
    let classified: std::collections::BTreeSet<_> = view
        .fields
        .iter()
        .filter(|field| !field.name.contains('.'))
        .map(|field| field.name.as_str())
        .collect();
    let serialized: std::collections::BTreeSet<_> = fields
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(classified, serialized);
    assert!(view.fields.iter().any(|field| {
        field.name == "updater.public_key" && field.access == firemage_config::FieldAccess::Locked
    }));
    for field in &view.fields {
        assert_eq!(
            view.host_only.contains(&field.name),
            field.access == firemage_config::FieldAccess::Locked
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[server]\nsession_ttl=600").unwrap();
    let overrides = Server {
        session_ttl: Some(900),
        ..Default::default()
    };
    let managed = ManagedConfig::new(Some(path.clone()), overrides.clone(), overrides);
    let view = managed.view().unwrap();
    assert!(
        managed
            .edit(
                ConfigEdit {
                    toml: "[server]\nsession_ttl=1".into(),
                    revision: view.revision,
                    keep_host_managed: false,
                },
                true
            )
            .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        "[server]\nsession_ttl=600"
    );
}

#[test]
fn editable_oidc_secrets_and_limits_save_without_changing_live_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let source = "[server]\noidc_issuer='https://id.example.test'\noidc_client_id='client'\noidc_client_secret='old-secret'\n";
    std::fs::write(&path, source).unwrap();
    let startup = firemage_config::read(&path, true).unwrap().server;
    let managed = ManagedConfig::new(Some(path.clone()), Server::default(), startup);
    let view = managed.view().unwrap();
    let updated = managed
        .edit(
            ConfigEdit {
                toml: view.toml.replace("<redacted>", "new-secret").replace(
                    "[server]",
                    "[server]\nlog_format='json'\nasset_max_bytes=8192",
                ),
                revision: view.revision,
                keep_host_managed: false,
            },
            true,
        )
        .unwrap();
    for name in ["oidc_client_secret", "log_format", "asset_max_bytes"] {
        assert!(updated.restart_required.contains(&name.to_owned()));
        assert!(!updated.host_only.contains(&name.to_owned()));
    }
    assert_eq!(
        managed.snapshot().oidc_client_secret.unwrap().expose(),
        "old-secret"
    );
    assert!(!updated.toml.contains("new-secret"));
    assert!(
        std::fs::read_to_string(path)
            .unwrap()
            .contains("new-secret")
    );
}

#[test]
fn oidc_proxy_bindings_require_stable_owner_and_proxy_ids() {
    use firemage_config::{OidcOutbound, OutboundConnection, OutboundRoute};
    let proxy = "11111111-1111-4111-8111-111111111111";
    let owner = "22222222-2222-4222-8222-222222222222";
    let mut binding = OidcOutbound {
        connection: OutboundConnection {
            route: OutboundRoute::Proxy {
                proxy: proxy.into(),
            },
            dns: None,
        },
        owner: Some(owner.into()),
    };
    binding.validate().unwrap();
    binding.owner = None;
    assert!(binding.validate().is_err());
    binding.owner = Some(owner.into());
    binding.connection.route = OutboundRoute::Proxy {
        proxy: "some-alias".into(),
    };
    assert!(binding.validate().is_err());
    binding.connection = OutboundConnection::direct();
    assert!(binding.validate().is_err());
    binding.owner = None;
    binding.validate().unwrap();
}

#[test]
fn stored_validation_allows_companion_fields_supplied_by_overrides() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    std::fs::write(
        &path,
        "[server]\noidc_issuer='https://identity.example.test'\n",
    )
    .unwrap();
    let overrides = Server {
        oidc_client_id: Some("client".into()),
        ..Default::default()
    };
    let startup = overrides
        .clone()
        .merge(firemage_config::read(&path, true).unwrap().server);
    let managed = ManagedConfig::new(Some(path), overrides, startup);
    let view = managed.view().unwrap();
    managed
        .edit(
            ConfigEdit {
                toml: view.toml.replace("[server]", "[server]\nsession_ttl=600"),
                revision: view.revision,
                keep_host_managed: false,
            },
            true,
        )
        .unwrap();
}

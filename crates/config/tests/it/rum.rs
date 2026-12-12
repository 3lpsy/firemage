use firemage_config::{ConfigEdit, ManagedConfig, Rum, Server};

#[test]
fn rum_defaults_are_neutral() {
    assert_eq!(
        Server::default().rum(),
        Rum {
            enabled: false,
            organization: String::new(),
            client_token: String::new(),
            site: String::new(),
            service: "firemage".into(),
            env: "production".into(),
            session_sample_rate: 100,
        }
    );
    assert_eq!(Rum::default().to_string(), "rum: off");
    assert_eq!(Rum::default().connect_origin(), None);
    Server::default().validate().unwrap();
}

#[test]
fn each_bad_rum_setting_is_refused_by_name() {
    let enabled = || Rum {
        enabled: true,
        organization: "example-org".into(),
        client_token: "example-token".into(),
        ..Default::default()
    };
    type Break = fn(&mut Rum);
    let cases: [(&str, Break); 8] = [
        ("rum.organization", |rum| rum.organization.clear()),
        ("rum.client_token", |rum| rum.client_token = "a b".into()),
        ("rum.site", |rum| rum.site = "https://rum.example".into()),
        ("rum.site", |rum| rum.site = "rum.example/rum".into()),
        ("rum.site", |rum| rum.site = "rum.example:70000".into()),
        ("rum.service", |rum| rum.service = "Firemage".into()),
        ("rum.env", |rum| rum.env.clear()),
        ("rum.session_sample_rate", |rum| {
            rum.session_sample_rate = 101
        }),
    ];
    for (key, break_it) in cases {
        let mut rum = enabled();
        break_it(&mut rum);
        let error = rum.validate().unwrap_err().to_string();
        assert!(error.starts_with(key), "{key}: {error}");
        rum.enabled = false;
        rum.validate().unwrap();
    }
    let on = enabled();
    on.validate().unwrap();
    assert_eq!(
        on.to_string(),
        "rum: on, site self, organization example-org"
    );
}

#[test]
fn rum_reads_from_the_server_table_and_refuses_unknown_keys() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        "[server.rum]\nenabled=true\norganization='example-org'\nclient_token='example-token'\nsite='rum.example'\n",
    )
    .unwrap();
    let rum = firemage_config::read(&path, true).unwrap().server.rum();
    assert_eq!(rum.connect_origin().as_deref(), Some("https://rum.example"));
    std::fs::write(&path, "[server.rum]\nenabeld=true\n").unwrap();
    assert!(firemage_config::read(&path, true).is_err());
}

#[test]
fn rum_cannot_be_changed_by_the_api() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[server]\n").unwrap();
    let startup = firemage_config::read(&path, true).unwrap().server;
    let managed = ManagedConfig::new(Some(path), Server::default(), startup);
    let view = managed.view().unwrap();
    let draft =
        "[server.rum]\nenabled=true\norganization='example-org'\nclient_token='example-token'\n";
    let error = managed
        .edit(
            ConfigEdit {
                toml: draft.into(),
                revision: view.revision,
                keep_host_managed: false,
            },
            false,
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("host-managed"), "{error}");
}

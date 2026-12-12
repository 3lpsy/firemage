use firemage_config::{Client, ClientForm, Config, NamedProfile, ProfileName};

#[test]
fn a_single_server_client_table_is_the_default_profile() {
    let source =
        "url = 'https://build.example.test'\noidc = true\nauth_token_path = 'session.toml'\n";
    let client: Client = toml::from_str(source).unwrap();
    assert_eq!(client.form(), ClientForm::Single);
    assert_eq!(client.default_profile_name(), Some("default"));
    assert_eq!(client.profile("default").unwrap().url, client.url);
    assert!(client.profile("missing").is_none());
    client.validate_profiles().unwrap();
    let output = toml::to_string(&client).unwrap();
    assert_eq!(
        toml::from_str::<toml::Value>(source).unwrap(),
        toml::from_str::<toml::Value>(&output).unwrap()
    );
}

#[test]
fn the_profile_form_parses_with_its_pointer_and_api_key() {
    let source = r#"
        [client]
        default = "build"
        [client.profiles.build]
        url = "https://build.example.test"
        apitoken = "saved-api-key"
        [client.profiles.build.client_oidc]
        proxy = {url = "http://proxy.example.test:3128"}
        [client.profiles.default]
        url = "https://other.example.test"
    "#;
    let config: Config = toml::from_str(source).unwrap();
    let client = config.client;
    assert_eq!(client.form(), ClientForm::Profiles);
    assert_eq!(client.default_profile_name(), Some("build"));
    assert_eq!(
        client.profile("default").unwrap().url.as_deref(),
        Some("https://other.example.test")
    );
    assert_eq!(
        client
            .profile("build")
            .unwrap()
            .apitoken
            .as_ref()
            .unwrap()
            .expose(),
        "saved-api-key"
    );
    assert!(client.profile("build").unwrap().client_oidc.is_some());
    client.validate_profiles().unwrap();
    let restored: Client = toml::from_str(&toml::to_string(&client).unwrap()).unwrap();
    assert_eq!(restored.default_profile_name(), Some("build"));
    assert_eq!(restored.profiles.len(), 2);
    assert_eq!(
        restored
            .profile("build")
            .unwrap()
            .apitoken
            .as_ref()
            .unwrap()
            .expose(),
        "saved-api-key"
    );
}

#[test]
fn profile_names_and_nesting_are_refused_with_their_line() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    let sentinel = "sentinel-NOT-FOR-ERRORS";
    let mut documents = [
        "Build",
        "-x",
        "with.dot",
        "a/b",
        "a_b",
        "12345678-1234-1234-1234-123456789abc",
    ]
    .into_iter()
    .map(|name| format!("[client.profiles.'{name}']\nurl='{sentinel}'\n"))
    .collect::<Vec<_>>();
    documents.extend([
        format!("[client]\ndefault='Bad-{sentinel}'\n"),
        format!("[client.profiles.build]\ndefault='{sentinel}'\n"),
        format!("[client.profiles.build]\nprofiles={{}}\nurl='{sentinel}'\n"),
        format!("[client.profiles.build.profiles.nested]\nurl='{sentinel}'\n"),
        format!("[client.profiles.build]\nbogus='{sentinel}'\n"),
    ]);
    for document in documents {
        std::fs::write(&path, document).unwrap();
        let error = firemage_config::read(&path, true).unwrap_err();
        for printed in [format!("{error:#}"), format!("{error:?}")] {
            assert!(printed.contains("line "), "{printed}");
            assert!(!printed.contains(sentinel), "{printed}");
        }
    }
    assert_eq!(ProfileName::new("default").unwrap().as_str(), "default");
    assert!(ProfileName::new("a".repeat(64)).is_err());
    assert!(ProfileName::new("a".repeat(63)).is_ok());
}

#[test]
fn mixed_settings_and_a_missing_pointer_are_cli_checks() {
    let config: Config = toml::from_str("[client]\ndefault='build'\nurl='secret-url'\napitoken='secret-key'\n[client.profiles.build]\nurl='https://build.example.test'\n").unwrap();
    assert_eq!(config.client.form(), ClientForm::Mixed);
    let error = config.client.validate_profiles().unwrap_err().to_string();
    assert!(error.contains("url, apitoken"), "{error}");
    assert!(error.contains("[client.profiles.build]"), "{error}");
    assert!(!error.contains("secret-"), "{error}");
    let missing: Config = toml::from_str(
        "[client]\ndefault='missing'\n[client.profiles.build]\nurl='https://build.example.test'\n",
    )
    .unwrap();
    assert_eq!(missing.client.form(), ClientForm::Profiles);
    assert!(
        missing
            .client
            .validate_profiles()
            .unwrap_err()
            .to_string()
            .contains("firemage profile default NAME")
    );
}

#[test]
fn an_explicitly_empty_profile_inventory_stays_in_profile_form() {
    let empty: Client = toml::from_str("").unwrap();
    assert_eq!(empty.form(), ClientForm::Empty);
    let profiles: Client = toml::from_str("[profiles]\n").unwrap();
    assert_eq!(profiles.form(), ClientForm::Profiles);
    assert_eq!(profiles.default_profile_name(), None);
    let serialized = toml::to_string(&profiles).unwrap();
    assert!(serialized.contains("[profiles]"), "{serialized}");
    let restored: Client = toml::from_str(&serialized).unwrap();
    assert_eq!(restored.form(), ClientForm::Profiles);
    assert!(NamedProfile::new(restored).is_err());
    let mut mutated = Client::default();
    mutated.profiles.insert(
        ProfileName::default(),
        NamedProfile::new(Client::default()).unwrap(),
    );
    mutated.profiles.clear();
    assert_eq!(mutated.form(), ClientForm::Profiles);
}

#[test]
fn merges_keep_file_profiles_and_only_api_keys_serialize() {
    let file: Client = toml::from_str("default='build'\n[profiles.build]\nurl='https://build.example.test'\napitoken='saved-key'\n").unwrap();
    let overrides = Client {
        url: Some("https://override.example.test".into()),
        ..Client::default()
    };
    let resolved = overrides.merge(file);
    assert_eq!(resolved.default_profile_name(), None);
    assert_eq!(resolved.default_profile.as_ref().unwrap().as_str(), "build");
    assert_eq!(
        resolved
            .profiles
            .get("build")
            .unwrap()
            .apitoken
            .as_ref()
            .unwrap()
            .expose(),
        "saved-key"
    );
    let tokens = Client {
        apitoken: Some("persistent-api-key".to_owned().into()),
        authtoken: Some("temporary-session".to_owned().into()),
        ..Client::default()
    };
    let serialized = toml::to_string(&tokens).unwrap();
    assert!(serialized.contains("persistent-api-key"));
    assert!(!serialized.contains("temporary-session"));
    assert!(!format!("{tokens:?}").contains("persistent-api-key"));
}

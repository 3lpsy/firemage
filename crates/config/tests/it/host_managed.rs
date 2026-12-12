use firemage_config::{ConfigEdit, ManagedConfig, Server};

// A declaration of editable fields alone keeps the listener, client table and signing key.
#[test]
fn keeping_host_managed_fields_saves_only_the_editable_declaration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let text = "[server]\nsession_ttl=600\nlisten='127.0.0.1:8000'\nallow_trusted_vms=false\n[client]\nurl='https://app.example.test'\n";
    std::fs::write(&path, text).unwrap();
    let startup = firemage_config::read(&path, true).unwrap().server;
    let managed = ManagedConfig::new(Some(path.clone()), Server::default(), startup);
    let revision = managed.view().unwrap().revision;
    let declared = "[server]\nsession_ttl=900\nlisten='0.0.0.0:1'\nallow_trusted_vms=true\n";
    let refused = managed.edit(
        ConfigEdit {
            toml: declared.into(),
            revision: revision.clone(),
            keep_host_managed: false,
        },
        false,
    );
    assert!(refused.is_err());
    let preview = managed
        .edit(
            ConfigEdit {
                toml: declared.into(),
                revision: revision.clone(),
                keep_host_managed: true,
            },
            false,
        )
        .unwrap();
    assert_eq!(preview.changed_fields, vec!["session_ttl".to_owned()]);
    managed
        .edit(
            ConfigEdit {
                toml: declared.into(),
                revision,
                keep_host_managed: true,
            },
            true,
        )
        .unwrap();
    let stored: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(stored["server"]["listen"].as_str(), Some("127.0.0.1:8000"));
    assert_eq!(stored["server"]["allow_trusted_vms"].as_bool(), Some(false));
    assert_eq!(stored["server"]["session_ttl"].as_integer(), Some(900));
    assert_eq!(
        stored["client"]["url"].as_str(),
        Some("https://app.example.test")
    );
    let again = managed.view().unwrap();
    let unchanged = managed
        .edit(
            ConfigEdit {
                toml: declared.into(),
                revision: again.revision,
                keep_host_managed: true,
            },
            false,
        )
        .unwrap();
    assert!(unchanged.changed_fields.is_empty());
}

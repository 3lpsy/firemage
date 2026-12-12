use crate::model::MountForm;
use firemage_mount_types::{MountSource, S3Backend};
use serde_json::json;

#[test]
fn new_form_uses_shared_ignore_defaults_and_preserves_empty_override() {
    let value = json!({"name":"workspace","source":{"kind":"local","path":"/srv/workspace"}});
    assert_eq!(
        MountForm::new(&value).definition(None).unwrap().ignore,
        firemage_mount_types::default_ignore_patterns()
    );
    let mut explicit = value;
    explicit["ignore"] = json!([]);
    assert!(
        MountForm::new(&explicit)
            .definition(None)
            .unwrap()
            .ignore
            .is_empty()
    );
}

#[test]
fn unrelated_mount_edits_preserve_literal_filter_spaces() {
    let patterns = json!([" private.txt", "trailing ", " ", "ordinary"]);
    let value = json!({"name":"workspace", "source":{"kind":"local","path":"/srv/workspace"},
        "include":patterns, "ignore":patterns});
    let mut form = MountForm::new(&value);
    form.conflict = "vm-wins".into();
    let saved = serde_json::to_value(form.definition(Some("workspace")).unwrap()).unwrap();
    assert_eq!(saved["include"], patterns);
    assert_eq!(saved["ignore"], patterns);
    assert_eq!(
        form.synchronization_summary(),
        "VM wins · 4 include · 4 exclude"
    );
}

#[test]
fn source_form_validates_modes_limits_and_storage_references() {
    let mut form = MountForm::new(
        &json!({"name":"workspace","source":{"kind":"local","path":"/srv/workspace"}}),
    );
    assert!(matches!(
        form.definition(None).unwrap().source,
        MountSource::Local { .. }
    ));
    form.kind = "garage".into();
    form.endpoint = "https://objects.example.com".into();
    form.region = "garage".into();
    form.bucket = "data".into();
    form.prefix = "workspace/".into();
    form.provider = "provider-id".into();
    form.connection = Some(firemage_wire::OutboundConnection {
        route: firemage_wire::OutboundRoute::Proxy {
            proxy: "11111111-1111-1111-1111-111111111111".into(),
        },
        dns: Some(firemage_wire::DestinationDns::Server),
    });
    assert!(matches!(
        form.definition(None).unwrap().source,
        MountSource::S3 {
            backend: S3Backend::Garage,
            connection: Some(_),
            ..
        }
    ));
    form.baseline_revisions = 17;
    assert_eq!(
        form.definition(None).unwrap().limits.max_baseline_revisions,
        17
    );
    form.file_mode = "4755".into();
    assert!(form.definition(None).is_err());
    form.file_mode = "0644".into();
    form.limits[0] = "zero".into();
    assert!(form.definition(None).is_err());
}

#[test]
fn section_summaries_follow_the_draft() {
    let mut form = MountForm::new(
        &json!({"name":"datasets","source":{"kind":"s3","backend":"garage","bucket":"datasets","prefix":"project/"}}),
    );
    assert_eq!(form.source_summary(), "Garage · datasets/project/");
    assert_eq!(
        form.synchronization_summary(),
        "Host wins · 1 include · 10 exclude"
    );
    assert_eq!(form.permissions_summary(), "Files 0644 · Directories 0755");
    assert_eq!(form.limits_summary(), "Defaults");
    form.kind = "local".into();
    form.path = "/srv/data".into();
    form.conflict = "vm-wins".into();
    form.ignores = "target/".into();
    form.uid = "1000".into();
    form.limits[5] = "1".into();
    assert_eq!(form.source_summary(), "Server directory · /srv/data");
    assert_eq!(
        form.synchronization_summary(),
        "VM wins · 1 include · 1 exclude"
    );
    assert_eq!(
        form.permissions_summary(),
        "Files 0644 · Directories 0755 · UID 1000"
    );
    assert_eq!(form.limits_summary(), "Custom");
}

/// New and renamed mounts follow the alias rule; an edit may keep the stored name.
#[test]
fn mount_names_follow_the_rule_unless_kept() {
    let form = MountForm::new(
        &json!({"name":"work_space","source":{"kind":"local","path":"/srv/workspace"}}),
    );
    let error = form.definition(None).unwrap_err();
    assert!(error.starts_with("mount name must be"), "{error}");
    assert!(form.definition(Some("work_space")).is_ok());
}

#[test]
fn include_defaults_and_explicit_empty_lists_round_trip() {
    let value = json!({"name":"workspace","source":{"kind":"local","path":"/srv/workspace"}});
    let mut form = MountForm::new(&value);
    assert_eq!(form.includes, "**");
    assert_eq!(form.definition(None).unwrap().include, vec!["**"]);
    form.includes = "src/**\nCargo.toml".into();
    form.ignores = "src/generated/**".into();
    let definition = form.definition(None).unwrap();
    let restored = MountForm::new(&serde_json::to_value(definition).unwrap());
    assert_eq!(restored.includes, form.includes);
    assert_eq!(restored.ignores, form.ignores);
    form.includes.clear();
    let definition = form.definition(None).unwrap();
    assert!(definition.include.is_empty());
    assert!(
        MountForm::new(&serde_json::to_value(definition).unwrap())
            .includes
            .is_empty()
    );
}

#[test]
fn s3_connection_retains_proxy_dns_and_explicit_direct_replaces_it() {
    let value = json!({"id":"mount-id","name":"source","source":{"kind":"s3","backend":"garage","endpoint":"https://objects.example.com","region":"garage","bucket":"bucket","prefix":"","credential_provider":"provider-id","connection":{"route":{"mode":"proxy","proxy":"11111111-1111-1111-1111-111111111111"},"dns":"proxy"}}});
    let mut form = MountForm::new(&value);
    let serialized = serde_json::to_value(form.definition(Some("source")).unwrap()).unwrap();
    assert_eq!(
        serialized["source"]["connection"],
        value["source"]["connection"]
    );
    form.connection = Some(firemage_wire::OutboundConnection::direct());
    let serialized = serde_json::to_value(form.definition(Some("source")).unwrap()).unwrap();
    assert_eq!(
        serialized["source"]["connection"],
        json!({"route":{"mode":"direct"}})
    );
    assert!(serialized["source"]["upstream_proxy"].is_null());
}

use firemage_wire::{
    LibraryNames, ManifestDocument, alias_from, ensure_alias, ensure_alias_change, is_alias,
};

#[test]
fn the_rule_takes_letters_digits_and_inner_dashes() {
    for value in ["a", "A1", "web-app", "a--b", "42", &"a".repeat(63)] {
        ensure_alias("VM name", value).unwrap();
    }
    let uuid = "0b4e8a2c-1f0d-4c4e-9a59-6f1d2b3c4d5e";
    for value in [
        "",
        &"a".repeat(64),
        "-a",
        "a-",
        "a_b",
        "a.b",
        "a/b",
        " a",
        "é",
        uuid,
    ] {
        assert!(!is_alias(value), "{value:?}");
        assert!(ensure_alias("VM name", value).is_err(), "{value:?}");
    }
    let error = ensure_alias("VM name", "build_runner").unwrap_err();
    assert_eq!(
        error.to_string(),
        "VM name must be 1-63 letters, digits or dashes, starting and ending with a letter or digit"
    );
    let error = ensure_alias("asset alias", uuid).unwrap_err();
    assert_eq!(error.to_string(), "asset alias cannot look like an ID");
    // The CLI resolves only lowercase UUIDs as IDs.
    assert!(is_alias(&uuid.to_uppercase()));
}

#[test]
fn a_stored_name_stays_editable_but_cannot_be_renamed_to_another_legacy_one() {
    ensure_alias_change("VM name", "build_runner", Some("build_runner")).unwrap();
    ensure_alias_change("VM name", "build-runner", Some("build_runner")).unwrap();
    assert!(ensure_alias_change("VM name", "build_runner2", Some("build_runner")).is_err());
    assert!(ensure_alias_change("VM name", "build_runner", None).is_err());
}

#[test]
fn derived_aliases_always_comply() {
    assert_eq!(alias_from("vmlinux-6.1", "").unwrap(), "vmlinux-6-1");
    assert_eq!(
        alias_from("ubuntu 22.04.ext4", "").unwrap(),
        "ubuntu-22-04-ext4"
    );
    assert_eq!(alias_from("..état_v1..", "-copy").unwrap(), "tat-v1-copy");
    assert_eq!(alias_from("ééé", "-copy"), None);
    // A cut that lands on a dash drops it, and the suffix always fits.
    let text = format!("{}-{}", "a".repeat(60), "b".repeat(10));
    assert_eq!(alias_from(&text, "-1").unwrap(), "a".repeat(60) + "-1");
    assert_eq!(alias_from(&"x".repeat(100), "-copy").unwrap().len(), 63);
    // An ID-shaped result is refused; a suffix makes it usable.
    let uuid = "0b4e8a2c-1f0d-4c4e-9a59-6f1d2b3c4d5e";
    assert_eq!(alias_from(uuid, ""), None);
    assert_eq!(alias_from(uuid, "-1").unwrap(), format!("{uuid}-1"));
}

#[test]
fn manifests_list_only_names_they_would_create_or_rename() {
    let document: ManifestDocument = serde_json::from_value(serde_json::json!({
        "version": 1,
        "secrets": ["GITHUB_TOKEN", "github-token", "OLD_TOKEN"],
        "kernels": [
            {"name": "vmlinux-6.1", "alias": "vmlinux-6.1"},
            {"name": "vmlinux-5.10", "alias": "linux_5"},
        ],
        "assets": [{"alias": "configs/app.env"}],
    }))
    .unwrap();
    let mut library = LibraryNames::default();
    library.secrets.insert("OLD_TOKEN".into());
    library
        .kernels
        .insert("vmlinux-6.1".into(), Some("vmlinux-6.1".into()));
    library
        .kernels
        .insert("vmlinux-5.10".into(), Some("linux-5".into()));
    assert_eq!(
        document.new_legacy_names(&library),
        [
            r#"secret "GITHUB_TOKEN""#,
            r#"kernel alias "linux_5""#,
            r#"asset "configs/app.env""#,
        ]
    );
    assert_eq!(document.new_legacy_names(&LibraryNames::default()).len(), 5);
}

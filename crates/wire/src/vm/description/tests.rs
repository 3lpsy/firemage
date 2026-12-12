use crate::{MAX_DESCRIPTION_CHARS, VmSpec};

fn spec(description: Option<&str>) -> VmSpec {
    let mut value = serde_json::json!({"name": "vm", "kernel": null, "rootfs": null,
        "initrd": null, "socket": null, "network": null, "metadata": null, "userdata": null});
    if let Some(description) = description {
        value["description"] = description.into();
    }
    serde_json::from_value(value).unwrap()
}

#[test]
fn descriptions_are_one_bounded_line_of_plain_text() {
    let longest = "é".repeat(MAX_DESCRIPTION_CHARS);
    for valid in [
        None,
        Some("Coding agents for the API, <b>not</b> HTML"),
        Some(&*longest),
    ] {
        assert!(spec(valid).ensure_description().is_ok(), "{valid:?}");
    }
    let too_long = "a".repeat(MAX_DESCRIPTION_CHARS + 1);
    for invalid in [
        "",
        " padded",
        "padded ",
        "two\nlines",
        "tab\there",
        "bell\u{7}",
        "next\u{2028}line",
        "reorder \u{202E}txt.exe",
        "isolate \u{2067}x\u{2069}",
        &too_long,
    ] {
        assert!(
            spec(Some(invalid)).ensure_description().is_err(),
            "{invalid:?}"
        );
    }
}

#[test]
fn an_unset_description_is_omitted_so_older_readers_accept_the_spec() {
    let plain = serde_json::to_value(spec(None)).unwrap();
    assert!(plain.get("description").is_none());
    let described = serde_json::to_value(spec(Some("Builds"))).unwrap();
    assert_eq!(described["description"], "Builds");
}

#[test]
fn a_description_change_is_live() {
    let changes = crate::vm_changed_fields(&spec(None), &spec(Some("Builds"))).unwrap();
    assert_eq!(
        changes,
        [crate::VmChangedField {
            field: "description".into(),
            requires_restart: false,
        }]
    );
}

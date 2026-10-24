use serde_json::json;

#[test]
fn catalog_filter_keys_on_trust_or_source_vm_and_totals_count_listed_rows() {
    let rows = [
        json!({"alias":"review-checkpoint","source_vm_name":"code-review","trusted":true,"size_bytes":5_798_205_850_u64}),
        json!({"alias":"baseline-ready","source_vm_name":"build-runner","trusted":false,"size_bytes":4_509_715_660_u64}),
        json!({"alias":"imported-runner","source_vm_name":"code-review","trusted":false,"size_bytes":4_939_212_390_u64}),
    ];
    let shown = |query: &str, filter: &str| {
        rows.iter()
            .filter(|row| crate::model::is_shown(row, query, filter))
            .map(|row| row["alias"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        shown("", ""),
        ["review-checkpoint", "baseline-ready", "imported-runner"]
    );
    assert_eq!(shown("", "trusted"), ["review-checkpoint"]);
    assert_eq!(
        shown("", "untrusted"),
        ["baseline-ready", "imported-runner"]
    );
    assert_eq!(
        shown("", "vm:code-review"),
        ["review-checkpoint", "imported-runner"]
    );
    assert_eq!(shown("IMPORTED", "vm:code-review"), ["imported-runner"]);
    assert!(shown("", "vm:missing").is_empty());
    assert_eq!(
        crate::model::source_names(&rows),
        ["build-runner", "code-review"]
    );
    assert_eq!(crate::model::totals(&rows), "3 snapshots · 14.2 GiB");
    assert_eq!(crate::model::totals(&rows[..1]), "1 snapshot · 5.4 GiB");
    assert_eq!(crate::model::totals(&[]), "0 snapshots · 0 B");
}

#[test]
fn restore_choices_disambiguate_aliases_across_owners() {
    let first = json!({"alias":"checkpoint", "id":"01234567-a", "owner_id":"first"});
    let second = json!({"alias":"checkpoint", "id":"01234567-b", "owner_id":"second"});
    let chosen = crate::model::snapshot_choice(&second);
    assert_ne!(crate::model::snapshot_choice(&first), chosen);
    let choices = [first, second];
    let selected = choices
        .iter()
        .find(|snapshot| crate::model::snapshot_choice(snapshot) == chosen)
        .unwrap();
    assert_eq!(selected["owner_id"], "second");
}

#[test]
fn capture_and_restore_require_distinct_lifecycle_states() {
    let mut vm = json!({"state":"paused", "spec":{"vcpus":2,"memory_mib":4096,"security":{"mode":"jailed"}}});
    let snapshot = json!({"vcpus":2,"memory_mib":4096});
    assert!(crate::model::is_capture_target(&vm));
    assert!(!crate::model::is_restore_target(&vm, &snapshot));
    for state in ["defined", "stopped", "failed"] {
        vm["state"] = json!(state);
        assert!(crate::model::is_restore_target(&vm, &snapshot));
        assert!(!crate::model::is_capture_target(&vm));
    }
    vm["spec"]["memory_mib"] = json!(2048);
    assert!(!crate::model::is_restore_target(&vm, &snapshot));
    vm["spec"]["memory_mib"] = json!(4096);
    vm["spec"]["security"]["mode"] = json!("trusted");
    assert!(!crate::model::is_restore_target(&vm, &snapshot));
}

#[test]
fn vm_inventory_uses_source_id_and_keeps_uploaded_snapshots_unbound() {
    let vm = json!({"id":"source-id", "spec":{"name":"renamed"}});
    assert!(crate::model::is_source_vm(
        &vm,
        &json!({"source_vm_id":"source-id", "source_vm_name":"original"})
    ));
    assert!(!crate::model::is_source_vm(
        &vm,
        &json!({"source_vm_id":"other-id", "source_vm_name":"renamed"})
    ));
    assert!(!crate::model::is_source_vm(
        &vm,
        &json!({"source_vm_id":null, "source_vm_name":"renamed"})
    ));
}

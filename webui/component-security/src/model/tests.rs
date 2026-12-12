use super::*;

#[test]
fn limits_preserve_permissions_assets_and_future_fields() {
    let spec = json!({"name":"worker", "vcpus":2, "future":true, "security":{"mode":"jailed"}, "environment":{"KEY":{"secret":"key"}}, "files":[{"path":"input"}], "network":{"network":"restricted"}});
    let mut draft = LimitsDraft::from_spec(&spec);
    draft.0[2] = "125".into();
    let edited = draft.apply(&spec).unwrap();
    assert_eq!(edited["security"]["cpu_percent"], 125);
    assert_eq!(edited["security"]["memory_overhead_mib"], 256);
    assert!(edited["security"]["file_size_mib"].is_null());
    assert_eq!(edited["future"], true);
    for field in ["name", "environment", "files", "network"] {
        assert_eq!(edited[field], spec[field]);
    }
}

#[test]
fn isolation_rows_show_units_for_set_values_and_placeholders_otherwise() {
    let draft = LimitsDraft::from_spec(
        &json!({"security":{"mode":"jailed","memory_overhead_mib":384,"pids_max":96,"open_files":192}}),
    );
    let rows: Vec<_> = (0..5).map(|index| draft.display(index)).collect();
    assert_eq!(rows, ["384 MiB", "96", "vCPUs × 100", "Automatic", "192"]);
    let mut draft = draft;
    draft.0[2] = "150".into();
    draft.0[3] = "2048".into();
    assert_eq!(draft.display(2), "150%");
    assert_eq!(draft.display(3), "2048 MiB");
}

#[test]
fn limits_reject_zero_negative_fractional_and_overflow_values() {
    for invalid in ["0", "-1", "1.5", "4294967296"] {
        let mut draft = LimitsDraft::from_spec(&json!({}));
        draft.0[1] = invalid.into();
        assert!(draft.apply(&json!({})).is_err());
    }
}

#[test]
fn existing_limits_require_a_stopped_vm_but_creation_drafts_are_editable() {
    for state in [
        "defined", "stopped", "failed", "ready", "running", "paused", "unknown",
    ] {
        let vm = json!({"state":state});
        assert_eq!(
            super::is_editable(&vm, false),
            matches!(state, "defined" | "stopped" | "failed")
        );
    }
    assert!(super::is_editable(&json!({}), true));
}

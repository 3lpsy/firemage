use super::*;

fn selection(shard: &str, case: &str, mode: Mode, revision: Revision) -> Selection {
    Selection {
        shard: shard.into(),
        case: case.into(),
        mode,
        revision,
    }
}

#[test]
fn matrix_keeps_its_versioned_shape() {
    let matrix = full_matrix();
    assert_eq!(
        matrix.len(),
        36 + 1 + 6 + 1 + 3 + 18 + 2 + 16 + 3 + 13 + 7 + 1
    );
    let inventory = shard_inventory().unwrap();
    assert_eq!(inventory["bulk-local-large"].len(), 6);
    assert_eq!(inventory["idle-a"].len(), 5);
    assert_eq!(inventory["idle-b"].len(), 5);
    assert_eq!(inventory["interactive"].len(), 20);
    assert_eq!(inventory["special"].len(), 19);
    assert_eq!(inventory["recovery"].len(), 14);
    assert_eq!(inventory["guests"], GUEST_CASES.map(String::from).to_vec());
    assert!(inventory["bulk-protocol-medium"].contains(&"bulk-duplicate-content".to_owned()));
}

#[test]
fn paired_rows_alternate_and_faults_run_instrumented_once() {
    let rows = expected_records("recovery", "").unwrap();
    assert_eq!(
        rows.iter()
            .filter(|row| row.2 == "instrumented-candidate")
            .count(),
        9
    );
    assert!(rows.contains(&("recovery-yield".into(), 0, "baseline")));
    let bulk = expected_records("bulk-local-large", "bulk-local-large-host-to-vm-default").unwrap();
    let order: Vec<_> = bulk.iter().map(|row| (row.1, row.2)).collect();
    assert_eq!(
        order,
        [
            (0, "baseline"),
            (0, "candidate"),
            (1, "candidate"),
            (1, "baseline"),
            (2, "baseline"),
            (2, "candidate")
        ]
    );
}

#[test]
fn selection_refuses_unauthorized_scopes() {
    assert!(
        selection(
            "guests",
            "guest-cold",
            Mode::Acceptance,
            Revision::Candidate
        )
        .ensure_valid()
        .is_err()
    );
    assert!(
        selection(
            "idle-a",
            "generated-sdk",
            Mode::Acceptance,
            Revision::Candidate
        )
        .ensure_valid()
        .is_err()
    );
    assert!(
        selection("idle-b", "", Mode::Acceptance, Revision::Baseline)
            .ensure_valid()
            .is_err()
    );
    assert!(
        selection(
            "idle-b",
            "generated-sdk",
            Mode::WorkerMemory,
            Revision::Baseline
        )
        .ensure_valid()
        .is_err()
    );
    assert!(
        selection(
            "interactive",
            "conflict-host-wins",
            Mode::FirstSync,
            Revision::Candidate
        )
        .ensure_valid()
        .is_err()
    );
    assert!(
        selection(
            "bulk-local-tiny",
            "bulk-local-tiny-host-to-vm-default",
            Mode::FirstSync,
            Revision::InstrumentedCandidate
        )
        .ensure_valid()
        .is_ok()
    );
    assert!(
        selection(
            "special",
            "workers-shared",
            Mode::FirstSync,
            Revision::InstrumentedCandidate
        )
        .ensure_valid()
        .is_err()
    );
}

#[test]
fn case_selection_reports_partial_coverage() {
    let chosen = selection(
        "idle-b",
        "generated-sdk",
        Mode::Acceptance,
        Revision::Candidate,
    );
    let metadata = chosen.metadata().unwrap();
    assert_eq!(metadata["scope"], "partial");
    assert_eq!(metadata["complete"], false);
    assert_eq!(metadata["omitted_cases"].as_array().unwrap().len(), 4);
    assert_eq!(metadata["full_shard_engine_rows"], 30);
    let diagnostic = selection(
        "idle-b",
        "generated-sdk",
        Mode::FirstSync,
        Revision::InstrumentedCandidate,
    )
    .metadata()
    .unwrap();
    assert_eq!(
        diagnostic["expected_records"],
        serde_json::json!([["generated-sdk", 0, "instrumented-candidate"]])
    );
    assert_eq!(diagnostic["batch_timing_schema"], "batch-attribution-v1");
}

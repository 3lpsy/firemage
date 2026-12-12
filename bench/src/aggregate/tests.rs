use super::check::ensure_report;
use super::identity::ensure_same_build;
use super::*;
use crate::matrix::{Mode, Revision, SHARD_SCHEMA, Selection};
use serde_json::{Value, json};
use std::fs;

const CASE: &str = "bulk-local-large-host-to-vm-default";

fn manifest() -> Value {
    json!({"schema": 1, "baseline": crate::bundle::BASELINE, "files": {}})
}

fn selection() -> Selection {
    Selection {
        shard: "bulk-local-large".into(),
        case: CASE.into(),
        mode: Mode::Acceptance,
        revision: Revision::Candidate,
    }
}

fn report() -> Value {
    let chosen = selection();
    let rows = chosen.records().unwrap();
    let records: Vec<Value> = rows.iter().map(|(case, pair, revision)| json!({"case": case, "pair": pair, "revision": revision, "status": "passed"})).collect();
    let mut report = json!({"schema": 1, "status": "partial", "manifest": manifest(), "shard": "bulk-local-large",
        "shard_schema": SHARD_SCHEMA, "selected_status": "passed", "records": records, "summary": {}});
    report
        .as_object_mut()
        .unwrap()
        .extend(chosen.metadata().unwrap().as_object().unwrap().clone());
    report
}

#[test]
fn case_reports_need_every_ordered_pair() {
    assert_eq!(
        ensure_report(&manifest(), &selection(), &report()).unwrap(),
        6
    );
    let mut reordered = report();
    reordered["records"].as_array_mut().unwrap().swap(0, 1);
    assert!(ensure_report(&manifest(), &selection(), &reordered).is_err());
    let mut failed = report();
    failed["records"][2]["status"] = json!("failed");
    assert!(ensure_report(&manifest(), &selection(), &failed).is_err());
    let mut other = report();
    other["manifest"]["baseline"] = json!("0");
    assert!(ensure_report(&manifest(), &selection(), &other).is_err());
    let mut widened = report();
    widened["complete"] = json!(true);
    assert!(ensure_report(&manifest(), &selection(), &widened).is_err());
}

#[test]
fn aggregate_indexes_a_verified_partial_selection() {
    let directory = tempfile::tempdir().unwrap();
    let manifest_path = directory.path().join("benchmark.json");
    fs::write(&manifest_path, serde_json::to_vec(&manifest()).unwrap()).unwrap();
    let report_path = directory.path().join("bulk-local-large.json");
    fs::write(&report_path, serde_json::to_vec(&report()).unwrap()).unwrap();
    let scope = Scope {
        selection: "bulk-local-large".into(),
        case: CASE.into(),
        mode: Mode::Acceptance,
        revision: Revision::Candidate,
    };
    let output = directory.path().join("out");
    assert!(
        aggregate(
            &manifest_path,
            &scope,
            std::slice::from_ref(&report_path),
            &output
        )
        .unwrap()
    );
    let index: Value =
        serde_json::from_slice(&fs::read(output.join("performance.json")).unwrap()).unwrap();
    assert_eq!(index["status"], "partial");
    assert_eq!(index["verified_engine_rows"], 6);
    assert_eq!(index["selected_engine_rows"], 6);
    assert_eq!(index["omitted_shards"].as_array().unwrap().len(), 12);
}

#[test]
fn full_aggregate_fails_when_any_shard_is_missing() {
    let directory = tempfile::tempdir().unwrap();
    let manifest_path = directory.path().join("benchmark.json");
    fs::write(&manifest_path, serde_json::to_vec(&manifest()).unwrap()).unwrap();
    let scope = Scope {
        selection: "all".into(),
        case: String::new(),
        mode: Mode::Acceptance,
        revision: Revision::Candidate,
    };
    let output = directory.path().join("out");
    assert!(!aggregate(&manifest_path, &scope, &[], &output).unwrap());
    let index: Value =
        serde_json::from_slice(&fs::read(output.join("performance.json")).unwrap()).unwrap();
    assert_eq!(index["errors"].as_array().unwrap().len(), 13);
    assert_eq!(index["complete"], false);
    let refused = Scope {
        selection: "all".into(),
        case: CASE.into(),
        mode: Mode::Acceptance,
        revision: Revision::Candidate,
    };
    assert!(aggregate(&manifest_path, &refused, &[], &output).is_err());
}

fn built(source: &str, probe: &str) -> Value {
    json!({"schema": 1, "source": source, "baseline": crate::bundle::BASELINE, "workload_profile": "full-v1",
        "resources": {"cpu_count": 4, "memory_mb": 8192}, "generator": "shake256-block-v1",
        "toolchain": {"rustc": "rustc 1.99.1", "image": "toolchain@sha256:00"},
        "files": {"firemage-mount-bench": {"size": 1, "sha256": probe}}})
}

#[test]
fn full_matrix_shards_share_build_inputs_not_bytes() {
    let source = "0123456789abcdef0123456789abcdef01234567";
    ensure_same_build(&built(source, "aa"), &built(source, "bb")).unwrap();
    let other = "1123456789abcdef0123456789abcdef01234567";
    assert!(ensure_same_build(&built(source, "aa"), &built(other, "aa")).is_err());
    let mut toolchain = built(source, "aa");
    toolchain["toolchain"]["image"] = json!("toolchain@sha256:11");
    assert!(ensure_same_build(&built(source, "aa"), &toolchain).is_err());
}

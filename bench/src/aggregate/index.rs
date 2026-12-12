use super::check::ensure_report;
use super::identity::ensure_same_build;
use crate::error::{Failure, Outcome};
use crate::jsonio::{atomic_json, digest_bytes, encoded, read_bounded};
use crate::matrix::{
    GUEST_CASES, Mode, Revision, SHARD_SCHEMA, SHARDS, Selection, expected_records, shard_inventory,
};
use crate::report::{MAX_REPORT, bounded};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// What an aggregate covers: every shard, or one shard with an optional case and diagnostic mode.
pub struct Scope {
    pub selection: String,
    pub case: String,
    pub mode: Mode,
    pub revision: Revision,
}

impl Scope {
    fn required(&self) -> Outcome<Vec<String>> {
        if self.selection == "all" {
            if !self.case.is_empty()
                || self.mode != Mode::Acceptance
                || self.revision != Revision::Candidate
            {
                return Err(Failure::failed(
                    "First-sync diagnostics and case selections require one exact engine shard",
                ));
            }
            return Ok(SHARDS.iter().map(|shard| shard.to_string()).collect());
        }
        self.for_shard(&self.selection).ensure_valid()?;
        Ok(vec![self.selection.clone()])
    }

    fn for_shard(&self, shard: &str) -> Selection {
        Selection {
            shard: shard.into(),
            case: self.case.clone(),
            mode: self.mode,
            revision: self.revision,
        }
    }
}

/// Verifies every required shard report against the bundle manifest and writes a bounded index.
pub fn aggregate(
    manifest: &Path,
    scope: &Scope,
    reports: &[PathBuf],
    output: &Path,
) -> Outcome<bool> {
    let manifest: Value = serde_json::from_slice(&read_bounded(manifest, 256 * 1024)?)?;
    let required = scope.required()?;
    let full_rows: usize = SHARDS
        .iter()
        .map(|shard| expected_records(shard, "").map(|rows| rows.len()))
        .sum::<Outcome<usize>>()?;
    let mut index: Map<String, Value> = crate::jsonio::into_object(
        json!({"schema": 1, "status": "failed", "manifest": manifest,
        "scope": if scope.selection == "all" { "full" } else { "partial" }, "selection": scope.selection, "complete": false,
        "selected_status": "failed", "required_shards": required,
        "omitted_shards": SHARDS.iter().filter(|shard| !required.iter().any(|name| name == *shard)).collect::<Vec<_>>(),
        "verified_engine_rows": 0, "full_inventory_engine_rows": full_rows, "verified_guest_cases": 0,
        "full_inventory_guest_cases": GUEST_CASES.len(), "shard_schema": SHARD_SCHEMA, "shards": [], "errors": [],
        "raw_samples": "Retained without truncation in the shard reports this index names by digest."}),
    )?;
    if !scope.case.is_empty() {
        let shard = &scope.selection;
        let inventory = shard_inventory()?;
        let omitted: Vec<&String> = inventory[shard.as_str()]
            .iter()
            .filter(|name| **name != scope.case)
            .collect();
        index.extend(crate::jsonio::into_object(json!({"case": scope.case, "selection_schema": "case-selection-v1", "required_cases": [scope.case],
            "omitted_cases": omitted, "selected_engine_rows": expected_records(shard, &scope.case)?.len(),
            "full_shard_engine_rows": expected_records(shard, "")?.len()}))?);
    }
    if scope.mode != Mode::Acceptance {
        let metadata = scope.for_shard(&scope.selection).metadata()?;
        index.extend(crate::jsonio::into_object(json!({"execution_mode": scope.mode.as_str(), "diagnostic_revision": scope.revision.as_str(), "scope": "diagnostic",
            "diagnostic_status": "failed", "selected_engine_rows": 1, "omitted_phases": metadata["omitted_phases"]}))?);
    }
    let (mut shards, mut errors) = (Vec::new(), Vec::new());
    for shard in &required {
        match verified_shard(
            &manifest,
            &scope.for_shard(shard),
            reports,
            scope.selection == "all",
        ) {
            Ok(entry) => shards.push(entry),
            Err(error) => {
                errors.push(json!({"shard": shard, "error": bounded(&error.message, 4096)}))
            }
        }
    }
    let rows: u64 = shards
        .iter()
        .filter_map(|entry| entry["record_count"].as_u64())
        .sum();
    let guests: usize = shards
        .iter()
        .map(|entry| entry["guest_cases"].as_array().map_or(0, Vec::len))
        .sum();
    let passed = errors.is_empty() && shards.len() == required.len();
    index.insert("verified_engine_rows".into(), json!(rows));
    index.insert("verified_guest_cases".into(), json!(guests));
    index.insert("shards".into(), json!(shards));
    index.insert("errors".into(), json!(errors));
    if passed {
        let complete = scope.selection == "all";
        index.insert("selected_status".into(), json!("passed"));
        index.insert("complete".into(), json!(complete));
        index.insert(
            "status".into(),
            json!(if complete { "passed" } else { "partial" }),
        );
        if scope.mode != Mode::Acceptance {
            index.extend(crate::jsonio::into_object(
                json!({"status": "diagnostic", "diagnostic_status": "passed", "complete": false}),
            )?);
        }
    }
    fs::create_dir_all(output)?;
    atomic_json(
        &output.join("performance.json"),
        &Value::Object(index.clone()),
        MAX_REPORT,
    )?;
    println!(
        "Benchmark selection={} status={} omitted_shards={}",
        scope.selection,
        index["status"].as_str().unwrap_or_default(),
        index["omitted_shards"].as_array().map_or(0, Vec::len)
    );
    Ok(passed)
}

/// The one report naming `selection.shard`, verified, with its digest and summary.
/// Across a full matrix each shard is checked against its own manifest from the same build inputs.
fn verified_shard(
    manifest: &Value,
    selection: &Selection,
    reports: &[PathBuf],
    across: bool,
) -> Outcome<Value> {
    let mut found = Vec::new();
    for path in reports {
        let raw = read_bounded(path, MAX_REPORT as u64)?;
        let report: Value = serde_json::from_slice(&raw)?;
        if report["shard"] == selection.shard.as_str() {
            found.push((path, raw, report));
        }
    }
    if found.len() != 1 {
        return Err(Failure::failed("Exact shard must have one report"));
    }
    let (path, raw, report) = found.remove(0);
    let own = if across {
        ensure_same_build(manifest, &report["manifest"])?;
        &report["manifest"]
    } else {
        manifest
    };
    let count = ensure_report(own, selection, &report)?;
    let diagnostic = (selection.mode != Mode::Acceptance).then(|| report["records"][0].clone());
    Ok(
        json!({"shard": selection.shard, "case": selection.case, "status": if selection.case.is_empty() { "passed" } else { "partial" },
        "report": path.file_name().map(|name| name.to_string_lossy().into_owned()), "report_sha256": digest_bytes(&raw), "manifest_sha256": digest_bytes(&encoded(own)),
        "record_count": count, "environment": report.get("environment"), "summary": report.get("summary").cloned().unwrap_or_else(|| json!({})),
        "guest_cases": report["guests"]["cases"].as_array().cloned().unwrap_or_default(), "elapsed_ns": report.get("elapsed_ns"),
        "diagnostic_result": diagnostic}),
    )
}

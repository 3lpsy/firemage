use super::instrumented::ensure_instrumented;
use crate::error::{Failure, Outcome};
use crate::matrix::{
    GUEST_CASES, Mode, Revision, SHARD_SCHEMA, Selection, execution_case, find_case, rows_value,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(super) fn refuse(message: &str) -> Failure {
    Failure::failed(message)
}

/// Checks one shard report against its exact selection and bundle identity; returns its verified rows.
pub fn ensure_report(manifest: &Value, selection: &Selection, report: &Value) -> Outcome<usize> {
    selection.ensure_valid()?;
    if selection.mode != Mode::Acceptance {
        return ensure_diagnostic(manifest, selection, report);
    }
    let case = selection.case.as_str();
    let expected_status = if case.is_empty() { "passed" } else { "partial" };
    if report["schema"].as_u64() != Some(1)
        || report["status"] != expected_status
        || report
            .get("case")
            .map_or("", |value| value.as_str().unwrap_or("?"))
            != case
        || report
            .get("execution_mode")
            .is_some_and(|mode| mode != "acceptance")
        || &report["manifest"] != manifest
        || report["shard"] != selection.shard.as_str()
        || report["shard_schema"] != SHARD_SCHEMA
    {
        return Err(refuse(
            "Shard report is incomplete or has the wrong identity",
        ));
    }
    if !case.is_empty() {
        let coverage = selection.coverage()?;
        let changed = coverage
            .as_object()
            .into_iter()
            .flatten()
            .any(|(key, value)| &report[key] != value);
        if report["selected_status"] != "passed" || report["complete"] != false || changed {
            return Err(refuse(
                "Case report omitted or changed its partial coverage scope",
            ));
        }
    }
    let ordered = selection.records()?;
    let expected = rows_value(&ordered);
    let mut seen = BTreeSet::new();
    let mut actual = Vec::new();
    for record in report["records"].as_array().into_iter().flatten() {
        let identity = json!([record["case"], record["pair"], record["revision"]]);
        let known = expected
            .as_array()
            .is_some_and(|rows| rows.contains(&identity));
        if !record["pair"].is_u64()
            || record["status"] != "passed"
            || !known
            || !seen.insert(identity.to_string())
        {
            return Err(refuse(
                "Shard report has unexpected, duplicate, or failed sample coverage",
            ));
        }
        actual.push(identity);
    }
    if Value::Array(actual) != expected {
        return Err(refuse(
            "Shard report omitted or reordered required paired samples",
        ));
    }
    let guests = &report["guests"];
    let names: Vec<&str> = guests["cases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|case| case["name"].as_str())
        .collect();
    if selection.shard == "guests" {
        let mut sorted = names.clone();
        sorted.sort_unstable();
        let mut required = GUEST_CASES.to_vec();
        required.sort_unstable();
        let failed = guests["cases"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|case| case.get("status").is_some_and(|status| status != "passed"));
        if guests["status"] != "passed" || sorted != required || failed {
            return Err(refuse(
                "Guest shard omitted, duplicated, or failed required guest coverage",
            ));
        }
    } else if !names.is_empty() {
        return Err(refuse("Engine shard unexpectedly reports guest cases"));
    }
    Ok(seen.len())
}

fn ensure_diagnostic(manifest: &Value, selection: &Selection, report: &Value) -> Outcome<usize> {
    let mut expected = selection.metadata()?;
    expected["diagnostic_status"] = json!("passed");
    let mismatched = expected
        .as_object()
        .into_iter()
        .flatten()
        .any(|(key, value)| &report[key] != value);
    if report["schema"].as_u64() != Some(1)
        || report["status"] != "diagnostic"
        || &report["manifest"] != manifest
        || report["shard"] != selection.shard.as_str()
        || report["shard_schema"] != SHARD_SCHEMA
        || report["summary"] != json!({})
        || mismatched
    {
        return Err(refuse(
            "Diagnostic report has the wrong scope or incomplete evidence",
        ));
    }
    let rows = report["records"].as_array().cloned().unwrap_or_default();
    let original =
        find_case(&selection.case).ok_or_else(|| refuse("Diagnostic case is not in the matrix"))?;
    let row = rows.first().cloned().unwrap_or(Value::Null);
    let guests = report
        .get("guests")
        .is_some_and(|guests| !guests.is_null() && guests != &json!({}));
    if rows.len() != 1
        || row["case"] != selection.case.as_str()
        || row["pair"] != 0
        || row["revision"] != selection.revision.as_str()
        || row["scope"] != "diagnostic"
        || row["status"] != "passed"
        || guests
        || row["case_config"] != execution_case(&original, selection.mode)?.metadata()?
    {
        return Err(refuse(
            "Diagnostic report requires exactly its authorized single execution",
        ));
    }
    let detail = &row["result"];
    if selection.mode == Mode::WorkerMemory {
        let binary = Revision::Candidate.binary();
        if row["fixture_config"] != original.metadata()?
            || row["mode"] != "worker"
            || row["binary"] != binary
            || row["binary_sha256"] != manifest["files"][binary]["sha256"]
        {
            return Err(refuse(
                "Worker diagnostic differs from its verified fixture or candidate binary",
            ));
        }
        crate::worker::validate_result(detail)?;
        return Ok(1);
    }
    let phase = &detail["initial_convergence"];
    let samples = detail["samples"].as_array().cloned().unwrap_or_default();
    let indices: Vec<u64> = phase["sample_indices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .collect();
    let mut unique = indices.clone();
    unique.sort_unstable();
    unique.dedup();
    let walls: Option<Vec<u64>> = indices
        .iter()
        .map(|index| {
            samples
                .get(*index as usize)
                .and_then(|sample| sample["wall_ns"].as_u64())
        })
        .collect();
    let consistent = !indices.is_empty()
        && unique.len() == indices.len()
        && phase["sample_indices"]
            .as_array()
            .is_some_and(|list| list.len() == indices.len())
        && walls
            .as_ref()
            .is_some_and(|walls| phase["sync_wall_ns"].as_u64() == Some(walls.iter().sum()))
        && detail["timing_schema"] == "convergence-v1"
        && detail["initial_sync_wall_ns"].is_u64()
        && ["oracle_wall_ns", "total_wall_ns"]
            .iter()
            .all(|field| phase[*field].is_u64());
    if !consistent {
        return Err(refuse(
            "Diagnostic report lacks completed strict convergence timings",
        ));
    }
    if selection.revision == Revision::InstrumentedCandidate {
        ensure_instrumented(manifest, &row, detail, original.mode, &indices, &samples)?;
    }
    Ok(1)
}

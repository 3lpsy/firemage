use crate::error::{Failure, Kind};
use crate::matrix::{Case, Mode, Revision};
use crate::report::bounded;
use serde_json::{Map, Value, json};
use std::path::Path;

/// The record skeleton of one case execution before its outcome is known.
pub fn record(
    case: &Case,
    fixture: &Case,
    revision: Revision,
    pair: u64,
    mode: Mode,
    manifest: &Value,
    batch_timing: bool,
) -> crate::error::Outcome<Map<String, Value>> {
    let mut record = crate::jsonio::into_object(
        json!({"case": case.name, "family": case.family, "mode": case.mode, "revision": revision.as_str(),
        "pair": pair, "status": "failed", "case_config": case.metadata()?}),
    )?;
    if mode != Mode::Acceptance {
        record.insert("scope".into(), json!("diagnostic"));
    }
    let binary = revision.binary();
    let sha = manifest["files"][binary]["sha256"].clone();
    if mode == Mode::WorkerMemory {
        record.insert("fixture_config".into(), fixture.metadata()?);
        record.insert("binary".into(), json!(binary));
        record.insert("binary_sha256".into(), sha.clone());
    }
    if batch_timing {
        record.insert("instrumented".into(), json!(true));
        record.insert("binary".into(), json!(binary));
        record.insert("binary_sha256".into(), sha);
    }
    Ok(record)
}

/// Folds a failed case into its record: incomplete coverage stays distinct from a failure.
pub fn apply_failure(record: &mut Map<String, Value>, error: &Failure, root: &Path) {
    if error.kind == Kind::Unsupported {
        record.insert("status".into(), json!("incomplete"));
        record.insert("error".into(), json!(bounded(&error.message, 4096)));
    } else {
        record.insert("error".into(), json!(bounded(&error.label(), 4096)));
    }
    let evidence = &error.evidence;
    if let Some(detail) = &evidence.diagnostics {
        record.insert("failure_diagnostics".into(), detail.clone());
    }
    if let Some(attribution) = &evidence.attribution {
        record.insert("failure_batch_attribution".into(), attribution.clone());
    }
    if let Some(memory) = &evidence.worker_memory {
        record.insert("failure_worker_memory".into(), memory.clone());
    }
    if evidence.retain_root {
        record.insert("retained_scratch".into(), json!(root.to_string_lossy()));
    }
    if let Some(samples) = &evidence.samples {
        record.insert("failure_samples".into(), json!(samples));
        record.insert(
            "failure_sample_scope".into(),
            json!("diagnostic only; the case failed validation or cleanup"),
        );
    } else if let Some(sample) = &evidence.sample {
        record.insert("failure_sample".into(), sample.clone());
    }
    if let Kind::Stopped(number) = error.kind {
        record.insert("stop_signal".into(), json!(number));
    }
}

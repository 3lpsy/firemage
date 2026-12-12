use super::record::{apply_failure, record};
use crate::control::{
    cleanup, ensure_running, is_case_expired, owned_root, remove_owned, reset_case_expiry,
    set_case_deadline, stop_signal,
};
use crate::error::{Failure, Outcome};
use crate::jsonio::atomic_json;
use crate::matrix::{Case, Mode, Revision, Selection, execution_case, full_matrix, is_fault_point};
use crate::objects::run_objects;
use crate::report::{
    MAX_REPORT, bounded, compact, completed_diagnostics, completion_line, progress,
    progress_deadline, summarize,
};
use crate::scenarios::{Run, run_case};
use crate::worker::run_worker_diagnostic;
use serde_json::{Map, Value, json};
use std::path::Path;
use std::time::{Duration, Instant};

/// Paths and identity one engine shard runs against.
pub struct Context<'a> {
    pub bundle: &'a Path,
    pub results: &'a Path,
    pub fixtures: &'a Path,
    pub scratch: &'a Path,
    pub manifest: &'a Value,
    pub selection: &'a Selection,
    pub started: Instant,
}

const SHARD_BUDGET: Duration = Duration::from_secs(90 * 60);

/// The revisions one pair runs, alternating which goes first; faults and diagnostics run once.
fn revisions(case: &Case, pair: u64, selection: &Selection) -> Vec<Revision> {
    if selection.mode != Mode::Acceptance {
        return vec![selection.revision];
    }
    if case.family == "recovery" && is_fault_point(case.variant) {
        return vec![Revision::InstrumentedCandidate];
    }
    if pair.is_multiple_of(2) {
        vec![Revision::Baseline, Revision::Candidate]
    } else {
        vec![Revision::Candidate, Revision::Baseline]
    }
}

/// Runs every selected engine case and pair serially, persisting the report after each record.
pub fn run_cases(context: &Context, report: &mut Map<String, Value>) -> Outcome<()> {
    let selection = context.selection;
    let required: Vec<String> = report["required_cases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    for (index, fixture) in full_matrix().into_iter().enumerate() {
        if !required.contains(&fixture.name) || selection.shard == "guests" {
            continue;
        }
        let case = execution_case(&fixture, selection.mode)?;
        let instrumented = case.family == "recovery" && is_fault_point(case.variant);
        let pairs = if instrumented || selection.mode != Mode::Acceptance {
            1
        } else {
            case.pairs
        };
        for pair in 0..pairs {
            for revision in revisions(&case, pair, selection) {
                ensure_running()?;
                if context.started.elapsed() >= SHARD_BUDGET {
                    return Err(Failure::timeout(
                        "engine shard exceeded its 90-minute budget",
                    ));
                }
                one(context, report, &case, &fixture, index, pair, revision)?;
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn one(
    context: &Context,
    report: &mut Map<String, Value>,
    case: &Case,
    fixture: &Case,
    index: usize,
    pair: u64,
    revision: Revision,
) -> Outcome<()> {
    let selection = context.selection;
    let letter = &revision.as_str()[..1];
    let name = format!("c{index:03}-p{pair}-{letter}");
    let root = owned_root(context.scratch, &name)?;
    let binary = context.bundle.join(revision.binary());
    let batch_timing =
        selection.mode == Mode::FirstSync && revision == Revision::InstrumentedCandidate;
    let mut row = record(
        case,
        fixture,
        revision,
        pair,
        selection.mode,
        context.manifest,
        batch_timing,
    )?;
    let started = Instant::now();
    let label = if selection.mode != Mode::Acceptance {
        "diagnostic iteration"
    } else {
        "pair"
    };
    println!(
        "Benchmark {}: {}, {label} {}",
        case.name,
        revision.as_str(),
        pair + 1
    );
    let left = SHARD_BUDGET
        .saturating_sub(context.started.elapsed())
        .as_secs();
    let limit = if selection.mode != Mode::Acceptance {
        3600
    } else {
        case.timeout
    };
    let deadline = Instant::now() + Duration::from_secs(limit.min(left).max(1));
    progress(
        Some("generation"),
        json!({"case": case.name, "revision": revision.as_str(), "pair": pair, "activity": null,
        "activity_received_ns": null, "activity_available": false, "completed_phases": {}, "row_status": "running"}),
    );
    progress_deadline(Some(deadline));
    set_case_deadline(deadline);
    let log = context.results.join(format!("bench-{name}.log"));
    let outcome = if selection.mode == Mode::WorkerMemory {
        run_worker_diagnostic(&binary, case, &root, &log, deadline)
    } else if case.family == "objects" {
        run_objects(&binary, case, &root, &log, context.fixtures)
    } else {
        let first_sync = selection.mode == Mode::FirstSync;
        run_case(
            &binary,
            case,
            &root,
            &log,
            Run {
                first_sync,
                deadline: first_sync.then_some(deadline),
                batch_timing,
            },
        )
    }
    .and_then(|result| ensure_running().map(|()| result));
    // Disarm the case alarm before cleanup: removing scratch must never expire a row.
    let expired = is_case_expired();
    reset_case_expiry();
    let mut stopped = None;
    match outcome {
        Ok(result) => {
            row.insert("status".into(), json!("passed"));
            if batch_timing
                && result.pointer("/batch_attribution/status") != Some(&json!("complete"))
            {
                row.insert("status".into(), json!("incomplete"));
                row.insert("error".into(), json!("Requested batch attribution is incomplete; retained oracle and timing evidence"));
            }
            row.insert("result".into(), compact(result));
        }
        Err(error) => {
            apply_failure(&mut row, &error, &root);
            if error.is_stop() {
                stopped = Some(error);
            }
        }
    }
    progress(Some("cleanup"), json!({}));
    progress_deadline(None);
    if !row.contains_key("retained_scratch")
        && let Err(error) = cleanup(|| remove_owned(&root, context.scratch))
    {
        row.insert("status".into(), json!("failed"));
        row.insert("cleanup_error".into(), json!(bounded(&error.message, 4096)));
    }
    if let Some(number) = stop_signal() {
        row.insert("status".into(), json!("failed"));
        row.insert("stop_signal".into(), json!(number));
    }
    if expired {
        row.insert("status".into(), json!("failed"));
        row.insert("case_timeout".into(), json!(true));
    }
    row.insert(
        "case_elapsed_ns".into(),
        json!(started.elapsed().as_nanos() as u64),
    );
    let row = Value::Object(row);
    let records = report
        .get_mut("records")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| crate::error::Failure::failed("benchmark report lacks its records list"))?;
    records.push(row.clone());
    let summary = summarize(records)?;
    report.insert("summary".into(), summary);
    atomic_json(
        &context.results.join("performance.json"),
        &Value::Object(report.clone()),
        MAX_REPORT,
    )?;
    let phases = row
        .get("result")
        .map(completed_diagnostics)
        .or_else(|| row.get("failure_diagnostics").cloned())
        .unwrap_or_else(|| json!({}));
    let error = row
        .get("cleanup_error")
        .or_else(|| row.get("error"))
        .cloned();
    progress(
        Some("case-complete"),
        json!({"row_status": row["status"], "completed_phases": phases, "error": error}),
    );
    println!("{}", completion_line(&row));
    stopped.map_or(Ok(()), Err)
}

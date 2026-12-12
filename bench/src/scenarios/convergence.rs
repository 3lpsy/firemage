use super::phase::{Phase, Roots};
use crate::control::{cleanup, remaining};
use crate::error::Outcome;
use crate::oracle::{Options, Sentinel, Snapshot, Visibility, snapshot, verify_roots};
use crate::report::{completed_diagnostics, progress};
use crate::session::Session;
use serde_json::{Map, Value, json};
use std::time::Instant;

/// Re-syncs every attachment until all roots match `expected` (at most eight rounds), then verifies.
pub fn converge(
    session: &mut Session,
    expected: &Snapshot,
    roots: &Roots,
    options: &Options,
    phase: &mut Phase,
    samples: &mut Vec<Value>,
) -> Outcome<Value> {
    for _ in 0..8 {
        if let Some(deadline) = session.deadline {
            remaining(deadline)?;
        }
        let mut converged = true;
        for root in roots.all() {
            if !phase.check(|| Ok(&snapshot(root, options)? == expected))? {
                converged = false;
                break;
            }
        }
        if converged {
            break;
        }
        for attachment in roots.attachments() {
            phase.sync(session, samples, attachment, json!({}))?;
        }
    }
    phase.check(|| verify_roots(expected, &roots.all(), options))?;
    if let Some(deadline) = session.deadline {
        remaining(deadline)?;
    }
    Ok(phase.finish(samples))
}

/// Receives the initial-sync timing before convergence, so a later failure still reports it.
pub type OnInitial<'a> = Option<&'a mut dyn FnMut(&Map<String, Value>)>;

/// Initial syncs on `attachments`, then full convergence, with first-visibility of a sentinel.
#[allow(clippy::too_many_arguments)]
pub fn sync_converged(
    session: &mut Session,
    expected: &Snapshot,
    roots: &Roots,
    options: &Options,
    samples: &mut Vec<Value>,
    sentinel: Option<Sentinel>,
    attachments: &[u64],
    on_initial: OnInitial,
) -> Outcome<Map<String, Value>> {
    let watched = sentinel.is_some();
    let visibility = Visibility::new(sentinel);
    let mut result = Map::new();
    let outcome = (|| -> Outcome<()> {
        let mut phase = Phase::watching(&visibility);
        for attachment in attachments {
            phase.sync(session, samples, *attachment, json!({}))?;
        }
        result.insert(
            "initial_sync_wall_ns".into(),
            samples[phase.indices[0]]["wall_ns"].clone(),
        );
        if let Some(on_initial) = on_initial {
            on_initial(&result);
        }
        progress(
            None,
            json!({"completed_phases": completed_diagnostics(&Value::Object(result.clone()))}),
        );
        let convergence = converge(session, expected, roots, options, &mut phase, samples)?;
        result.insert("initial_convergence".into(), convergence);
        progress(
            None,
            json!({"completed_phases": completed_diagnostics(&Value::Object(result.clone()))}),
        );
        Ok(())
    })();
    let observed = cleanup(|| visibility.finish());
    outcome?;
    let (mut first, cpu) = observed?;
    let total = result["initial_convergence"]["total_wall_ns"]
        .as_u64()
        .unwrap_or_default();
    if first.is_some_and(|first| first > total) {
        first = None;
    }
    result.insert("first_correct_visibility_ns".into(), json!(first));
    if watched && cpu.is_some() {
        result.insert("visibility_oracle_cpu_ns".into(), json!(cpu));
    }
    Ok(result)
}

/// Reopens the probe, re-syncs every attachment and checks the oracle; reopen time is separate.
pub fn validate_reopened(
    session: &mut Session,
    samples: &mut Vec<Value>,
    attachments: &[u64],
    oracle: impl FnOnce() -> Outcome<()>,
) -> Outcome<Value> {
    progress(Some("reopen"), json!({}));
    let started = Instant::now();
    session.request("reopen", json!({}), false, 600.0)?;
    let reopen_ns = started.elapsed().as_nanos() as u64;
    let mut phase = Phase::default();
    for attachment in attachments {
        phase.sync(session, samples, *attachment, json!({}))?;
    }
    phase.check(oracle)?;
    let mut result = phase.finish(samples);
    let object = result
        .as_object_mut()
        .ok_or_else(|| crate::error::Failure::failed("reopen phase report is not an object"))?;
    object.remove("total_wall_ns");
    object.insert("reopen_wall_ns".into(), json!(reopen_ns));
    Ok(result)
}

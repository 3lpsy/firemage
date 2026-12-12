use super::check::refuse;
use crate::error::Outcome;
use crate::matrix::Revision;
use crate::report::validate_batch_evidence;
use serde_json::Value;

/// An instrumented first-sync row: its exact fault-enabled binary, complete attribution and ordered checkpoints.
pub(super) fn ensure_instrumented(
    manifest: &Value,
    row: &Value,
    detail: &Value,
    mode: &str,
    indices: &[u64],
    samples: &[Value],
) -> Outcome<()> {
    let binary = Revision::InstrumentedCandidate.binary();
    if row["instrumented"] != true
        || row["binary"] != binary
        || row["binary_sha256"] != manifest["files"][binary]["sha256"]
        || detail["oracle_status"] != "passed"
    {
        return Err(refuse(
            "Instrumented diagnostic differs from its verified binary or oracle",
        ));
    }
    let attribution = &detail["batch_attribution"];
    validate_batch_evidence(attribution, mode, true)?;
    let checkpoints = attribution["checkpoints"].as_array().map_or(0, Vec::len) as u64;
    let mut references = Vec::new();
    for index in indices {
        let sample = &samples[*index as usize];
        let mut observed = 0u64;
        for attempt in sample["resumed_passes"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(std::iter::once(&sample["probe"]))
        {
            let reference = attempt["batch_checkpoint"]
                .as_u64()
                .filter(|reference| *reference < checkpoints);
            let (Some(reference), Some(request), Some(wait)) = (
                reference,
                attempt["request_wall_ns"].as_u64(),
                attempt["observer_wait_ns"].as_u64(),
            ) else {
                return Err(refuse(
                    "Instrumented sync pass omitted its terminal checkpoint or clocks",
                ));
            };
            observed += request + wait;
            references.push(reference);
        }
        if observed > sample["wall_ns"].as_u64().unwrap_or_default() {
            return Err(refuse(
                "Instrumented request and observer durations exceed sample elapsed time",
            ));
        }
    }
    if references != (0..checkpoints).collect::<Vec<_>>() {
        return Err(refuse(
            "Instrumented pass references omitted or reordered timing boundaries",
        ));
    }
    Ok(())
}

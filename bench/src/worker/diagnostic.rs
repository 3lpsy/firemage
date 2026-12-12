use super::background::{background_sync, bind_writer, call};
use super::procfs::ProcFs;
use super::proof::{Proof, cleanup, record_memory};
use super::tracker::{Key, Shared, Tracker};
use super::validate::validate_evidence;
use crate::control::{ensure_running, remaining};
use crate::corpus::tree;
use crate::error::{Failure, Outcome};
use crate::matrix::Case;
use crate::metrics::{Observer, Root, Sampler, page_size};
use crate::oracle::{Options, payload_bytes, snapshot, storage_bytes, to_value, verify_roots};
use crate::report::{progress, retain};
use crate::scenarios::Roots;
use crate::session::Session;
use serde_json::{Map, Value, json};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

const PHASES: [&str; 2] = ["initial_convergence", "post_reopen_validation"];

/// One bounded full-SDK resource proof through the production confined worker, initial and reopened.
pub fn run_worker_diagnostic(
    binary: &Path,
    case: &Case,
    root: &Path,
    log: &Path,
    deadline: Instant,
) -> Outcome<Value> {
    if case.mode != "worker"
        || case.direction != "vm-to-host"
        || case.attachments != 1
        || case.variant != "sdk"
    {
        return Err(Failure::failed(
            "worker resource proof requires one guest-to-host SDK attachment",
        ));
    }
    progress(Some("generation"), json!({}));
    let roots = Roots::create(root, 1)?;
    let config = case.config(root);
    let options = Options {
        ignored: Vec::new(),
        max_file_bytes: Some(case.max_file_bytes()),
        file_timestamps: true,
    };
    let generated = Instant::now();
    tree(&roots.guests[0], case.count, case.size, true, false, false)?;
    let expected = snapshot(&roots.guests[0], &options)?;
    fs::write(
        root.join("expected.json"),
        serde_json::to_vec(&to_value(&expected))?,
    )?;
    let mut result = Map::new();
    for (key, value) in [
        ("timing_schema", json!("convergence-v1")),
        (
            "generation_ns",
            json!(generated.elapsed().as_nanos() as u64),
        ),
        ("payload_bytes", json!(payload_bytes(&expected))),
        ("entries", json!(expected.len())),
        ("source_storage", storage_bytes(&roots.guests[0])),
        ("samples", json!([])),
        ("oracle_status", json!("pending")),
    ] {
        result.insert(key.into(), value);
    }
    let tracker = Arc::new(Mutex::new(Tracker::new(ProcFs::new("/proc", page_size()))));
    let proof = Proof {
        deadline,
        roots: &roots,
        expected: &expected,
        options: &options,
        tracker: &tracker,
    };
    let outcome = measure(binary, &config, log, &proof, &mut result)
        .and_then(|()| ensure_running())
        .and_then(|()| validate_evidence(&result["worker_memory"], true));
    match outcome {
        Ok(()) => Ok(Value::Object(result)),
        Err(error) => Err(retain(&result, error)),
    }
}

/// The measured phases, then cleanup that always runs and decides whether the root may be removed.
fn measure(
    binary: &Path,
    config: &Value,
    log: &Path,
    proof: &Proof,
    result: &mut Map<String, Value>,
) -> Outcome<()> {
    let setup = Instant::now();
    let mut session = match Session::open(binary, config, log, false, Some(proof.deadline)) {
        Ok(session) => session,
        Err(error) => {
            record_memory(proof, result);
            return Err(error);
        }
    };
    result.insert(
        "session_setup_ns".into(),
        json!(setup.elapsed().as_nanos() as u64),
    );
    let mut sampler = None;
    let earlier = (|| -> Outcome<()> {
        session.require(&["worker", "background-start", "poll", "reopen"])?;
        let root = Root {
            pid: session.pid() as i32,
            role: "probe".into(),
            start: None,
        };
        let observer: Box<dyn Observer> = Box::new(Shared(Arc::clone(proof.tracker)));
        sampler = Some(Sampler::start(
            vec![root],
            Some(session.root.join("state")),
            Some(observer),
        ));
        phases(&mut session, proof, result)?;
        result.insert("oracle_status".into(), json!("passed"));
        Ok(())
    })()
    .err();
    let cleanup_error = cleanup(&mut session, sampler, proof, result);
    record_memory(proof, result);
    if let Some(cleanup_error) = cleanup_error {
        // An unconfirmed writer exit keeps the case root for inspection instead of deleting under it.
        let mut error = Failure::failed(format!("worker cleanup unconfirmed: {cleanup_error}"));
        error.evidence.retain_root = true;
        error.evidence.samples = Some(session.samples.clone());
        return Err(error);
    }
    match earlier {
        Some(mut error) => {
            error.evidence.samples = Some(session.samples.clone());
            Err(error)
        }
        None => Ok(()),
    }
}

fn phases(session: &mut Session, proof: &Proof, result: &mut Map<String, Value>) -> Outcome<()> {
    let deadline = proof.deadline;
    let initial = bind_writer(proof.tracker, deadline)?;
    for phase in PHASES {
        let mut reopen_wall = None;
        let current: Key = if phase == "post_reopen_validation" {
            progress(Some("reopen"), json!({"worker_status": null}));
            let reopened = Instant::now();
            call(session, "reopen", deadline, json!({}))?;
            reopen_wall = Some(reopened.elapsed().as_nanos() as u64);
            proof.lock().ensure_exited(initial)?;
            bind_writer(proof.tracker, deadline)?
        } else {
            initial
        };
        let started = Instant::now();
        let sample = background_sync(session, deadline)?;
        let samples = result
            .get_mut("samples")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| {
                crate::error::Failure::failed("diagnostic report lacks its samples list")
            })?;
        let index = samples.len();
        samples.push(sample.clone());
        if phase == "initial_convergence" {
            result.insert("initial_sync_wall_ns".into(), sample["wall_ns"].clone());
        }
        progress(Some("verification"), json!({"worker_status": null}));
        let checked = Instant::now();
        verify_roots(proof.expected, &proof.roots.all(), proof.options)?;
        let oracle_wall = checked.elapsed().as_nanos() as u64;
        remaining(deadline)?;
        proof.lock().checkpoint(current)?;
        let mut timing = json!({"sync_wall_ns": sample["wall_ns"], "oracle_wall_ns": oracle_wall, "sample_indices": [index],
            "total_wall_ns": started.elapsed().as_nanos() as u64});
        if let Some(reopen_wall) = reopen_wall {
            timing["reopen_wall_ns"] = json!(reopen_wall);
        }
        result.insert(phase.into(), timing);
        let completed: Map<String, Value> = PHASES
            .iter()
            .filter_map(|key| Some((key.to_string(), result.get(*key)?.clone())))
            .collect();
        progress(None, json!({"completed_phases": completed}));
    }
    Ok(())
}

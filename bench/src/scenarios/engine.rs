use super::phase::Roots;
use super::sharing::sharing;
use super::workload::workload;
use crate::control::{clean, cleanup, run_bounded};
use crate::corpus::{Held, special, tree, write_file};
use crate::error::{Failure, Outcome};
use crate::matrix::Case;
use crate::oracle::{Options, payload_bytes, snapshot, storage_bytes, to_value};
use crate::recovery::{FaultObserver, run_recovery};
use crate::report::{completed_diagnostics, progress, retain};
use crate::session::Session;
use serde_json::{Map, Value, json};
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

const COMMAND_BOUND: Duration = Duration::from_secs(10);

/// How a run measures one case: acceptance, first-sync diagnostic, or instrumented first-sync.
#[derive(Clone, Copy, Default)]
pub struct Run {
    pub first_sync: bool,
    pub deadline: Option<Instant>,
    pub batch_timing: bool,
}

fn options_for(case: &Case) -> Options {
    let ignored = if case.variant == "ignored-churn" {
        vec![b"ignored".to_vec()]
    } else {
        vec![]
    };
    Options {
        ignored,
        max_file_bytes: Some(case.max_file_bytes()),
        file_timestamps: true,
    }
}

fn generate(case: &Case, active: &Path) -> Outcome<Held> {
    let tree_variants = [
        "yield",
        "cancel",
        "source-disconnect",
        "endpoint-restart",
        "enospc",
        "batch-before-ack",
    ];
    if case.family == "recovery" && !tree_variants.contains(&case.variant) {
        write_file(&active.join("payload"), 16 << 20, 100, false)?;
        return Ok(Vec::new());
    }
    if case.family == "special" {
        return special(active, case.variant, case.max_file_bytes());
    }
    tree(
        active,
        case.count,
        case.size,
        case.variant == "sdk",
        case.variant == "whole-seconds",
        case.variant == "duplicate",
    )?;
    let held = if matches!(case.variant, "symlinks" | "sockets") {
        special(active, case.variant, 16 << 20)?
    } else {
        Vec::new()
    };
    Ok(held)
}

/// One engine case: generate, sync to strict convergence, run its family's workload and reopen.
pub fn run_case(binary: &Path, case: &Case, root: &Path, log: &Path, run: Run) -> Outcome<Value> {
    progress(Some("generation"), json!({}));
    let roots = Roots::create(root, case.attachments)?;
    let active = if case.direction == "vm-to-host" {
        roots.guests[0].clone()
    } else {
        roots.source.clone()
    };
    let mut config = case.config(root);
    if run.batch_timing {
        if !run.first_sync || !matches!(case.mode, "local" | "protocol") || case.attachments != 1 {
            return Err(Failure::failed(
                "batch timing requires a single-attachment first-sync diagnostic",
            ));
        }
        config["batch_timing"] = json!(true);
    }
    let options = options_for(case);
    let generation = Instant::now();
    let held = generate(case, &active)?;
    let expected = snapshot(&active, &options)?;
    // The protection target lives outside every endpoint, as for any family that names it.
    if case.variant == "protection" {
        write_file(&root.join("outside"), 64, 999, false)?;
    }
    let generation_ns = generation.elapsed().as_nanos() as u64;
    fs::write(
        root.join("expected.json"),
        serde_json::to_vec(&to_value(&expected))?,
    )?;
    let mut result: Map<String, Value> = crate::jsonio::into_object(
        json!({"timing_schema": "convergence-v1", "generation_ns": generation_ns,
        "payload_bytes": payload_bytes(&expected), "entries": expected.len(), "source_storage": storage_bytes(&active),
        "samples": [], "config": config}),
    )?;
    let mut fault = None;
    let mut mounted = false;
    let mut batch = None;
    let outcome = (|| -> Outcome<()> {
        if case.family == "recovery" {
            if crate::matrix::is_fault_point(case.variant) {
                let observer = FaultObserver::bind(root, case.variant)?;
                config["fault"] = observer.config();
                fault = Some(observer);
            }
            if case.variant == "enospc" {
                let mut mount = clean("mount");
                mount
                    .args(["-t", "tmpfs", "-o", "size=32m,mode=0700", "none"])
                    .arg(root.join("state"));
                run_bounded(&mut mount, COMMAND_BOUND)?;
                mounted = true;
            }
        }
        let session = Session::open(binary, &config, log, run.first_sync, run.deadline)?;
        batch = session.batch.clone();
        let mut samples = Vec::new();
        let body = session.scoped(|session| {
            result.insert("hello".into(), Value::Object(session.hello.clone()));
            if run.first_sync {
                session.require(&["live-activity"])?;
            }
            if case.family == "recovery" {
                result.extend(run_recovery(
                    session,
                    case,
                    &expected,
                    &roots,
                    &options,
                    fault.as_ref(),
                )?);
                return Ok(());
            }
            if case.family == "sharing" {
                result.extend(sharing(
                    session, case, &expected, &roots, &options, binary, root, log,
                )?);
                return Ok(());
            }
            workload(
                session,
                case,
                expected.clone(),
                &roots,
                &active,
                &options,
                &mut samples,
                &mut result,
                run,
                root,
            )
        });
        if !samples.is_empty() {
            result.insert("samples".into(), json!(samples));
        }
        body
    })();
    let mut problems = Vec::new();
    if run.batch_timing
        && let Some(batch) = &batch
    {
        result.insert("batch_attribution".into(), batch.evidence());
    }
    progress(
        Some("cleanup"),
        json!({"completed_phases": completed_diagnostics(&Value::Object(result.clone()))}),
    );
    cleanup(|| {
        if let Some(fault) = fault {
            fault.close();
        }
        if mounted && run_bounded(clean("umount").arg(root.join("state")), COMMAND_BOUND).is_err() {
            problems.push("cannot unmount the bounded private scratch filesystem");
        }
    });
    drop(held);
    match (outcome, problems.first()) {
        (Err(error), _) => Err(retain(&result, error)),
        (Ok(()), Some(problem)) => Err(retain(&result, Failure::failed(*problem))),
        (Ok(()), None) => Ok(Value::Object(result)),
    }
}

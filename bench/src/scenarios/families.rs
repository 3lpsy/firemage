use super::convergence::sync_converged;
use super::phase::{Roots, observed_sync};
use crate::control::pause;
use crate::corpus::{mutate, write_file};
use crate::error::{Failure, Outcome};
use crate::jsonio::digest;
use crate::matrix::Case;
use crate::metrics::Sampler;
use crate::oracle::{Options, Sentinel, Snapshot, snapshot, verify_roots};
use crate::report::progress;
use crate::session::{Session, roots_of};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// Three full audit intervals of idle syncs, with optional ignored churn, then a strict oracle.
pub fn idle(
    session: &mut Session,
    case: &Case,
    roots: &Roots,
    expected: &Snapshot,
    options: &Options,
    samples: &mut Vec<Value>,
) -> Outcome<Map<String, Value>> {
    progress(Some("idle"), json!({}));
    let audit = session
        .hello
        .get("audit_interval_ms")
        .and_then(Value::as_u64)
        .filter(|audit| *audit > 0)
        .ok_or_else(|| {
            Failure::unsupported("probe does not report the actual full-audit interval")
        })?;
    let stop = Arc::new(AtomicBool::new(false));
    let churn = if case.variant == "ignored-churn" {
        let ignored = roots.source.join("ignored");
        std::fs::create_dir(&ignored)?;
        let stop = Arc::clone(&stop);
        Some(thread::spawn(move || {
            let mut ordinal = 0;
            while !stop.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(50));
                let _ = write_file(&ignored.join("changing"), 1024, ordinal, false);
                ordinal += 1;
            }
        }))
    } else {
        None
    };
    let sampler = Sampler::start(
        roots_of(&session.pids()?),
        Some(session.root.join("state")),
        None,
    );
    let mut indices = Vec::new();
    let measured = (|| -> Outcome<()> {
        for _ in 0..3 {
            let deadline = Instant::now() + Duration::from_secs_f64(audit as f64 / 1000.0 + 0.05);
            while Instant::now() < deadline {
                let sample = observed_sync(session, 0, None, json!({}))?;
                indices.push(samples.len());
                samples.push(sample);
                progress(Some("idle"), json!({}));
                pause(
                    deadline
                        .saturating_duration_since(Instant::now())
                        .as_secs_f64()
                        .min(5.0),
                )?;
            }
        }
        progress(Some("verification"), json!({}));
        verify_roots(expected, &roots.all(), options)
    })();
    stop.store(true, Ordering::SeqCst);
    if let Some(churn) = churn {
        let _ = churn.join();
    }
    let processes = sampler.finish()?;
    measured?;
    crate::jsonio::into_object(
        json!({"idle_sample_indices": indices, "idle_processes": processes, "audit_intervals": 3, "audit_interval_ms": audit}),
    )
}

/// Twenty single edits of one kind, each synced to strict convergence with edit visibility.
pub fn interactive(
    session: &mut Session,
    case: &Case,
    roots: &Roots,
    options: &Options,
    samples: &mut Vec<Value>,
) -> Outcome<Map<String, Value>> {
    let (active, target) = if case.direction == "vm-to-host" {
        (&roots.guests[0], &roots.source)
    } else {
        (&roots.source, &roots.guests[0])
    };
    let mut edits = Vec::new();
    for ordinal in 0..20u64 {
        mutate(active, case.variant, ordinal)?;
        let expected = snapshot(active, options)?;
        let sentinel = if case.variant == "edit" {
            let relative = format!("d{:04}/f{ordinal:06}", ordinal / 256);
            Some(Sentinel {
                path: target.join(&relative),
                sha256: digest(&active.join(&relative))?,
                size: std::fs::metadata(active.join(&relative))?.len(),
            })
        } else {
            None
        };
        edits.push(Value::Object(sync_converged(
            session,
            &expected,
            roots,
            options,
            samples,
            sentinel,
            &[0],
            None,
        )?));
    }
    crate::jsonio::into_object(json!({"interactive_samples": edits}))
}

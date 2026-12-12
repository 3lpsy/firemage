#![allow(unsafe_code)]
use super::fault::FaultObserver;
use super::interrupt::interruption;
use super::recovered::{recovered_timings, replace_at_boundary};
use crate::error::{Failure, Outcome};
use crate::matrix::{Case, is_fault_point};
use crate::metrics::process_record;
use crate::oracle::{Options, Snapshot, snapshot};
use crate::scenarios::{Roots, observed_sync};
use crate::session::{Measure, Session};
use serde_json::{Map, Value, json};
use std::fs;
use std::io::Write;
use std::thread;
use std::time::{Duration, Instant};

fn kill_group(pid: i32) {
    // SAFETY: kills the probe's own process group, which this harness created.
    unsafe { libc::killpg(pid, libc::SIGKILL) };
}

fn joined(handle: &thread::ScopedJoinHandle<'_, Outcome<Value>>, seconds: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while !handle.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    handle.is_finished()
}

/// Recovery: an observed named fault or real interruption, then reopen, convergence and a second reopen.
pub fn run_recovery(
    session: &mut Session,
    case: &Case,
    expected: &Snapshot,
    roots: &Roots,
    options: &Options,
    fault: Option<&FaultObserver>,
) -> Outcome<Map<String, Value>> {
    let mut samples = Vec::new();
    let mut expected = expected.clone();
    let evidence = if is_fault_point(case.variant) {
        let fault = fault.ok_or_else(|| Failure::failed("fault case lacks its observer"))?;
        match boundary(
            session,
            case,
            roots,
            options,
            fault,
            &mut expected,
            &mut samples,
        )? {
            Boundary::Crashed(event) => {
                let mut config = session.config.clone();
                config.remove("fault");
                session.close()?;
                let log = session.root.join("recovery.log");
                let recovered = Session::open(
                    &session.binary.clone(),
                    &Value::Object(config),
                    &log,
                    false,
                    None,
                )?;
                return recovered.scoped(|recovered| {
                    let mut result =
                        recovered_timings(recovered, &expected, roots, options, samples)?;
                    result.insert("fault".into(), event);
                    result.insert("timing_class".into(), json!("fault-instrumented"));
                    Ok(result)
                });
            }
            Boundary::Resumed(event) => event,
        }
    } else {
        interruption(session, case, &mut samples)?
    };
    session.request("reopen", json!({}), false, 600.0)?;
    let mut result = recovered_timings(session, &expected, roots, options, samples)?;
    result.insert(
        "fault".into(),
        if evidence.is_null() {
            json!(case.variant)
        } else {
            evidence
        },
    );
    result.insert("timing_class".into(), json!("fault-instrumented"));
    Ok(result)
}

enum Boundary {
    Crashed(Value),
    Resumed(Value),
}

/// Runs a sync on its own thread until the named hook fires, then crashes or resumes it.
fn boundary(
    session: &mut Session,
    case: &Case,
    roots: &Roots,
    options: &Options,
    fault: &FaultObserver,
    expected: &mut Snapshot,
    samples: &mut Vec<Value>,
) -> Outcome<Boundary> {
    let points: Vec<&str> = session
        .hello
        .get("fault_points")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !points.contains(&case.variant) {
        return Err(Failure::unsupported(format!(
            "required instrumented fault point unavailable: {}",
            case.variant
        )));
    }
    if case.variant == "watch-overflow-observed" {
        samples.push(observed_sync(session, 0, None, json!({}))?);
        let maximum: u64 = fs::read_to_string("/proc/sys/fs/inotify/max_queued_events")?
            .trim()
            .parse()
            .map_err(std::io::Error::other)?;
        if maximum > 1_000_000 {
            return Err(Failure::unsupported(
                "inotify queue exceeds the declared churn budget",
            ));
        }
        for index in 0..maximum * 2 + 1 {
            let path = roots.source.join(format!("overflow-{index}"));
            fs::File::create(&path)?;
            fs::remove_file(&path)?;
        }
    }
    let pid = session.pid() as i32;
    thread::scope(|scope| {
        let work = scope.spawn(|| {
            session.measured(Measure {
                allow_error: true,
                ..Measure::default()
            })
        });
        let observed = fault.observe(pid);
        let finish = |work: thread::ScopedJoinHandle<'_, Outcome<Value>>,
                      seconds: u64|
         -> Outcome<Option<Value>> {
            if !joined(&work, seconds) {
                kill_group(pid);
                let _ = work.join();
                return Err(Failure::timeout("resumed fault operation did not complete"));
            }
            Ok(work
                .join()
                .map_err(|_| Failure::failed("fault controller thread panicked"))?
                .ok())
        };
        let (event, mut peer) = match observed {
            Ok(found) => found,
            Err(error) => {
                kill_group(pid);
                let _ = finish(work, 10);
                return Err(error);
            }
        };
        match case.variant {
            "scan-read-replace" | "watch-overflow-observed" => {
                let released = (|| -> Outcome<()> {
                    if case.variant == "scan-read-replace" {
                        replace_at_boundary(&event, roots)?;
                        *expected = snapshot(&roots.source, options)?;
                    }
                    peer.write_all(b"C")?;
                    Ok(())
                })();
                // A probe parked at the hook never resumes on its own; stop it before failing.
                if let Err(error) = released {
                    kill_group(pid);
                    let _ = finish(work, 10);
                    return Err(error);
                }
                let sample = finish(work, 40)?.ok_or_else(|| {
                    Failure::failed("fault synchronization did not return evidence")
                })?;
                samples.push(sample);
                Ok(Boundary::Resumed(event))
            }
            _ => {
                let emitter = event["pid"].as_i64().unwrap_or_default() as i32;
                if process_record(emitter).is_none() {
                    kill_group(pid);
                    let _ = finish(work, 10);
                    return Err(Failure::failed(
                        "fault emitter exited before controlled crash",
                    ));
                }
                // SAFETY: the emitter is verified above as an owned probe process.
                unsafe { libc::kill(emitter, libc::SIGKILL) };
                if let Some(sample) = finish(work, 40).map_err(|_| {
                    Failure::timeout(
                        "crashed fault operation did not release its controller thread",
                    )
                })? {
                    samples.push(sample);
                }
                Ok(Boundary::Crashed(event))
            }
        }
    })
}

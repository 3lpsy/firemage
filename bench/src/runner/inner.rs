#![allow(unsafe_code)]
use super::cases::{Context, run_cases};
use super::guests::run_guest_suite;
use crate::bundle::{RESOURCES, executable_preflight, prerequisites};
use crate::control::{
    SESSION_UID, clean, ensure_identity_free, ensure_running, run_bounded, scratch_dir, stop_signal,
};
use crate::corpus::GENERATOR;
use crate::error::{Failure, Outcome};
use crate::jsonio::{atomic_json, digest};
use crate::matrix::{Mode, SHARD_SCHEMA, Selection};
use crate::report::{LiveProgress, MAX_REPORT, bounded, progress, progress_deadline};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

fn run(program: &str, args: &[&str]) -> Outcome<()> {
    run_bounded(clean(program).args(args), Duration::from_secs(10))
}

fn set_limit(resource: libc::__rlimit_resource_t, value: u64) -> Outcome<()> {
    let limit = libc::rlimit {
        rlim_cur: value,
        rlim_max: value,
    };
    // SAFETY: sets this process's own limit from a valid struct.
    if unsafe { libc::setrlimit(resource, &limit) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

/// Refuses an allocation that differs from full-v1: four CPUs and a nominal 8 GiB.
fn ensure_resources(manifest: &Value) -> Outcome<()> {
    let memory = fs::read_to_string("/proc/meminfo")?
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))
        .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
        .unwrap_or_default()
        * 1024;
    // SAFETY: sysconf has no preconditions.
    let cpus = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) } as u64;
    let declared = json!({"cpu_count": RESOURCES.0, "memory_mb": RESOURCES.1});
    if manifest["resources"] != declared
        || cpus != RESOURCES.0
        || !(7u64 << 30..=8u64 << 30).contains(&memory)
    {
        return Err(Failure::failed(
            "allocation does not match full-v1 resources: 4 CPUs and nominal 8 GiB RAM",
        ));
    }
    Ok(())
}

/// The measurement child, inside private network, mount and PID namespaces as root.
pub fn child(
    bundle: &Path,
    results: &Path,
    fixtures: &Path,
    selection: &Selection,
    parent_netns: &str,
    manifest: &Value,
    guest_host: Option<&Path>,
) -> Outcome<i32> {
    selection.ensure_valid()?;
    // Only `unshare --pid --fork` makes this process 1; anything else would remount the host.
    // SAFETY: getpid has no preconditions.
    if unsafe { libc::getpid() } != 1 {
        return Err(Failure::failed(
            "the measurement child must be its PID namespace's first process",
        ));
    }
    if fs::read_link("/proc/self/ns/net")?.to_string_lossy() == parent_netns {
        return Err(Failure::failed(
            "measurement child did not enter a private network namespace",
        ));
    }
    run("mount", &["--make-rprivate", "/"])?;
    run("ip", &["link", "set", "lo", "up"])?;
    set_limit(libc::RLIMIT_CORE, 0)?;
    set_limit(libc::RLIMIT_NOFILE, 4096)?;
    set_limit(libc::RLIMIT_AS, 2 << 30)?;
    ensure_identity_free()?;
    ensure_resources(manifest)?;
    let mut report: Map<String, Value> = crate::jsonio::into_object(
        json!({"schema": 1, "status": "running", "profile": "full-v1", "manifest": manifest,
        "shard": selection.shard, "shard_schema": SHARD_SCHEMA, "generator": GENERATOR,
        "generator_sha256": manifest["files"]["firemage-bench"]["sha256"], "records": [], "summary": {},
        "unavailable_metrics": ["physical host I/O pressure", "syscall counts and sync latency",
            "watch/cache miss reasons without instrumentation", "exact worker operation activity history"],
        "worker_activity_scope": "current-at-completion-poll, excluded from exact operation counter comparisons"}),
    )?;
    report.extend(
        selection
            .metadata()?
            .as_object()
            .cloned()
            .unwrap_or_default(),
    );
    if !selection.case.is_empty() {
        report.insert("selected_status".into(), json!("failed"));
    }
    let scratch = scratch_dir(Path::new("/var/tmp"), "fm-bench-")?;
    let started = Instant::now();
    let scope = json!({"shard": selection.shard, "case": selection.case, "execution_mode": selection.mode.as_str(),
        "diagnostic_revision": selection.revision.as_str()});
    let live = LiveProgress::start(results.join("benchmark-live.json"), scope)?;
    let measured = (|| -> Outcome<()> {
        if (selection.shard == "guests") != guest_host.is_some() {
            return Err(Failure::failed(
                "the guests shard, and only it, runs on a prepared guest host",
            ));
        }
        let mut environment =
            prerequisites(fixtures, &scratch, guest_host, selection.shard == "objects")?;
        environment["bundle_execution"] = json!({"path": bundle.to_string_lossy(), "manifest_sha256": digest(&bundle.join("benchmark.json"))?,
            "session_uid": SESSION_UID, "checks": executable_preflight(bundle, manifest)?});
        report.insert("environment".into(), environment);
        if manifest["workload_profile"] != "full-v1" {
            return Err(Failure::failed(
                "only the reviewed full-v1 profile is supported",
            ));
        }
        let context = Context {
            bundle,
            results,
            fixtures,
            scratch: &scratch,
            manifest,
            selection,
            started,
        };
        run_cases(&context, &mut report)?;
        ensure_running()?;
        let actual: Vec<Value> = report["records"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| json!([row["case"], row["pair"], row["revision"]]))
            .collect();
        let mut unique = actual.iter().map(Value::to_string).collect::<Vec<_>>();
        unique.sort();
        unique.dedup();
        if unique.len() != actual.len()
            || Value::Array(actual) != crate::matrix::rows_value(&selection.records()?)
        {
            return Err(Failure::failed(
                "shard evidence does not contain every required case, pair and revision in order",
            ));
        }
        let mut success = report["records"]
            .as_array()
            .into_iter()
            .flatten()
            .all(|row| row["status"] == "passed");
        if let Some(host) = guest_host {
            let (passed, guests) = run_guest_suite(bundle, host, results)?;
            report.insert("guests".into(), guests);
            success = passed;
        }
        let status = match (success, selection.mode, selection.case.is_empty()) {
            (false, _, _) => "failed",
            (true, Mode::Acceptance, true) => "passed",
            (true, Mode::Acceptance, false) => "partial",
            (true, _, _) => "diagnostic",
        };
        report.insert("status".into(), json!(status));
        Ok(())
    })();
    if let Err(error) = measured {
        report.insert("status".into(), json!("failed"));
        report.insert("error".into(), json!(bounded(&error.label(), 4096)));
    }
    report.insert(
        "elapsed_ns".into(),
        json!(started.elapsed().as_nanos() as u64),
    );
    if fs::read_dir(&scratch)
        .map(|mut entries| entries.next().is_none())
        .unwrap_or(false)
    {
        fs::remove_dir(&scratch)?;
    } else {
        report.insert("status".into(), json!("failed"));
        report.insert("retained_scratch".into(), json!(scratch.to_string_lossy()));
    }
    if let Some(number) = stop_signal() {
        report.insert("status".into(), json!("failed"));
        report.insert("stop_signal".into(), json!(number));
    }
    progress_deadline(None);
    progress(Some("complete"), json!({"row_status": report["status"]}));
    if let Err(error) = live.close() {
        report.insert("status".into(), json!("failed"));
        report.insert(
            "telemetry_error".into(),
            json!(bounded(&error.message, 512)),
        );
    }
    let status = report["status"].as_str().unwrap_or("failed").to_owned();
    if selection.mode != Mode::Acceptance {
        report.insert(
            "diagnostic_status".into(),
            json!(if status == "diagnostic" {
                "passed"
            } else {
                "failed"
            }),
        );
    }
    if !selection.case.is_empty() {
        report.insert(
            "selected_status".into(),
            json!(if matches!(status.as_str(), "partial" | "diagnostic") {
                "passed"
            } else {
                "failed"
            }),
        );
    }
    atomic_json(
        &results.join("performance.json"),
        &Value::Object(report),
        MAX_REPORT,
    )?;
    ensure_running()?;
    Ok(
        if matches!(status.as_str(), "passed" | "partial" | "diagnostic") {
            0
        } else {
            1
        },
    )
}

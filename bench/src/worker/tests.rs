use super::procfs::{ADDRESS_SPACE, ProcFs};
use super::status::validate_status;
use super::tracker::Tracker;
use super::validate::validate_evidence;
use super::*;
use crate::metrics::ProcessRecord;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

const LIMITS: &str = "Limit                     Soft Limit           Hard Limit           Units     \n\
Max cpu time              unlimited            unlimited            seconds   \n\
Max core file size        0                    0                    bytes     \n\
Max open files            128                  128                  files     \n\
Max address space         2147483648           2147483648           bytes     \n";

fn write_process(root: &Path, pid: i32, start: u64, threads: u64, limits: &str) {
    let directory = root.join(pid.to_string());
    fs::create_dir_all(&directory).unwrap();
    let fields = [
        "S",
        "1",
        "7",
        "7",
        "0",
        "-1",
        "0",
        "0",
        "0",
        "0",
        "0",
        "5",
        "6",
        "0",
        "0",
        "20",
        "0",
        &threads.to_string(),
        "0",
        &start.to_string(),
        "1048576",
        "256",
    ];
    fs::write(
        directory.join("stat"),
        format!("{pid} (worker) {}\n", fields.join(" ")),
    )
    .unwrap();
    fs::write(directory.join("status"), "Name:\tworker\nUid:\t1900\t1900\t1900\t1900\nNoNewPrivs:\t1\nSeccomp:\t2\nVmPeak:\t    4096 kB\nVmHWM:\t    2048 kB\n").unwrap();
    fs::write(directory.join("limits"), limits).unwrap();
    fs::write(
        directory.join("cmdline"),
        b"/worker\0--internal-mount-worker\0",
    )
    .unwrap();
}

fn record(pid: i32, start: u64, threads: u64) -> ProcessRecord {
    ProcessRecord {
        pid,
        parent: 1,
        start,
        state: "S".into(),
        cpu_ns: 0,
        rss: 8192,
        vsize: 1 << 20,
        threads,
        io: None,
    }
}

#[test]
fn tracker_binds_checkpoints_and_confirms_exit() {
    let proc = tempfile::tempdir().unwrap();
    write_process(proc.path(), 4242, 98765, 2, LIMITS);
    let mut tracker = Tracker::new(ProcFs::new(proc.path(), 4096));
    assert_eq!(tracker.bind().unwrap(), None);
    tracker.observe(&record(4242, 98765, 2), false, false);
    let key = tracker.bind().unwrap().unwrap();
    assert_eq!(key, (4242, 98765));
    tracker.observe(&record(4242, 98765, 6), false, false);
    tracker.checkpoint(key).unwrap();
    assert!(tracker.ensure_exited(key).is_err());
    fs::remove_dir_all(proc.path().join("4242")).unwrap();
    tracker.ensure_exited(key).unwrap();
    let writer = &tracker.evidence()["writers"][0];
    assert_eq!(writer["policy"]["uid"], 1900);
    assert_eq!(
        writer["policy"]["address_space_bytes"],
        json!([ADDRESS_SPACE, ADDRESS_SPACE])
    );
    assert_eq!(writer["initial"]["kernel_peak_virtual_bytes"], 4096 * 1024);
    assert_eq!(writer["initial"]["kernel_peak_rss_bytes"], 2048 * 1024);
    assert_eq!(writer["peaks"]["threads"], 6);
    assert_eq!(writer["exited"], true);
    // One writer is not complete evidence: finish keeps the refusal as a reason.
    assert_eq!(tracker.finish()["status"], "incomplete");
}

#[test]
fn tracker_refuses_a_wrong_policy_and_ignores_other_commands() {
    let proc = tempfile::tempdir().unwrap();
    write_process(
        proc.path(),
        10,
        1,
        2,
        &LIMITS.replace(
            "2147483648           2147483648",
            "4294967296           4294967296",
        ),
    );
    write_process(proc.path(), 11, 1, 2, LIMITS);
    fs::write(
        proc.path().join("11/cmdline"),
        b"/usr/bin/firemage-mount-bench\0--session\0",
    )
    .unwrap();
    let mut tracker = Tracker::new(ProcFs::new(proc.path(), 4096));
    tracker.observe(&record(11, 1, 2), false, false);
    assert_eq!(tracker.evidence()["writers"], json!([]));
    tracker.observe(&record(10, 1, 2), false, false);
    let error = tracker.bind().unwrap_err();
    assert!(
        error
            .message
            .contains("worker confinement differs from the required policy"),
        "{}",
        error.message
    );
}

fn observation(threads: u64, at: u64) -> Value {
    json!({"observed_monotonic_ns": at, "rss_bytes": 10, "virtual_bytes": 20, "threads": threads,
        "kernel_peak_rss_bytes": 30, "kernel_peak_virtual_bytes": 40})
}

fn writer(pid: u64, initial_threads: u64, peak_threads: u64) -> Value {
    json!({"pid": pid, "proc_starttime": 9, "samples": 3, "exited": true,
        "policy": {"uid": 1900, "address_space_bytes": [ADDRESS_SPACE, ADDRESS_SPACE], "open_files": [128, 128],
            "core_bytes": [0, 0], "no_new_privs": 1, "seccomp": 2},
        "initial": observation(initial_threads, 1), "latest": observation(peak_threads, 3), "final": observation(peak_threads, 2),
        "peaks": {"rss_bytes": 10, "virtual_bytes": 20, "threads": peak_threads, "kernel_peak_rss_bytes": 30, "kernel_peak_virtual_bytes": 40}})
}

fn evidence() -> Value {
    json!({"schema": "worker-memory-v1", "status": "complete", "writers": [writer(5, 2, 5), writer(6, 2, 2)], "reasons": [],
        "scope": "per-writer sampled peaks with kernel memory high-water marks"})
}

#[test]
fn evidence_requires_both_exited_confined_writers_and_helper_threads() {
    validate_evidence(&evidence(), true).unwrap();
    let mut running = evidence();
    running["writers"][1]["exited"] = json!(false);
    assert!(validate_evidence(&running, true).is_err());
    let mut unconfined = evidence();
    unconfined["writers"][0]["policy"]["seccomp"] = json!(0);
    assert!(validate_evidence(&unconfined, true).is_err());
    let mut no_policy = evidence();
    no_policy["writers"][0]["policy"] = Value::Null;
    assert!(validate_evidence(&no_policy, true).is_err());
    let mut serial = evidence();
    serial["writers"][0] = writer(5, 2, 4);
    assert!(
        validate_evidence(&serial, true)
            .unwrap_err()
            .message
            .contains("three-helper")
    );
    let mut collecting = evidence();
    collecting["status"] = json!("collecting");
    collecting["writers"] = json!([writer(5, 2, 2)]);
    validate_evidence(&collecting, false).unwrap();
}

fn status() -> Value {
    json!({"schema": 1, "scope": "current-worker-status", "attachment": "guest-0", "operation_id": "op-1", "sequence": 1,
        "observed_monotonic_ns": 50, "state": "live", "revision": 3, "active_attachment": "guest-0", "error": null,
        "activity": {"phase": "staging", "operations_completed": 4, "operations_total": null, "metrics": {"phase_ns": {"staging": 7}}}})
}

#[test]
fn status_observations_are_bounded() {
    validate_status(&status(), Some(100)).unwrap();
    assert!(validate_status(&status(), Some(10)).is_err());
    let mut zero = status();
    zero["sequence"] = json!(0);
    assert!(validate_status(&zero, None).is_err());
    let mut phase = status();
    phase["activity"]["phase"] = json!("idle");
    assert!(validate_status(&phase, None).is_err());
    let mut metric = status();
    metric["activity"]["metrics"]["staging_bytes_total"] = json!(-1);
    assert!(validate_status(&metric, None).is_err());
}

fn sample(wall: u64) -> Value {
    json!({"wall_ns": wall, "probe": {"ok": true, "result": {"worker_result": {"state": "committed"}}},
        "resumed_passes": [{"ok": true, "result": {"worker_result": {"state": "yielded"}}}]})
}

fn result() -> Value {
    json!({"timing_schema": "convergence-v1", "oracle_status": "passed", "entries": 81600, "payload_bytes": 81_920_000,
        "session_setup_ns": 5, "worker_memory": evidence(), "samples": [sample(100), sample(70)], "initial_sync_wall_ns": 100,
        "initial_convergence": {"sample_indices": [0], "sync_wall_ns": 100, "oracle_wall_ns": 9, "total_wall_ns": 120},
        "post_reopen_validation": {"sample_indices": [1], "sync_wall_ns": 70, "oracle_wall_ns": 9, "total_wall_ns": 80, "reopen_wall_ns": 4},
        "processes": {"samples": 12, "error": null}})
}

#[test]
fn results_need_both_phases_and_typed_outcomes() {
    validate_result(&result()).unwrap();
    let mut missing = result();
    missing["samples"].as_array_mut().unwrap().pop();
    assert!(
        validate_result(&missing)
            .unwrap_err()
            .message
            .contains("initial and reopened")
    );
    let mut short = result();
    short["post_reopen_validation"]["total_wall_ns"] = json!(78);
    assert!(validate_result(&short).is_err());
    let mut failed = result();
    failed["samples"][0]["resumed_passes"][0]["result"]["worker_result"]["state"] =
        json!("committed");
    assert!(validate_result(&failed).is_err());
    let mut unsampled = result();
    unsampled["processes"]["samples"] = json!(0);
    assert!(validate_result(&unsampled).is_err());
}

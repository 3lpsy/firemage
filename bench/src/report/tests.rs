use super::*;
use serde_json::{Value, json};

fn sample(wall: u64) -> Value {
    json!({"wall_ns": wall})
}

fn phase(indices: &[u64], samples: &[u64]) -> Value {
    let sync: u64 = indices.iter().map(|index| samples[*index as usize]).sum();
    json!({"sample_indices": indices, "sync_wall_ns": sync, "oracle_wall_ns": 5, "total_wall_ns": sync + 5})
}

fn record(case: &str, family: &str, revision: &str, walls: &[u64], extra: Value) -> Value {
    let mut result = json!({"timing_schema": "convergence-v1", "initial_sync_wall_ns": walls[0],
        "samples": walls.iter().map(|wall| sample(*wall)).collect::<Vec<_>>(),
        "initial_convergence": phase(&[0], walls),
        "post_reopen_validation": {"sample_indices": [walls.len() as u64 - 1], "sync_wall_ns": walls[walls.len() - 1], "oracle_wall_ns": 1, "reopen_wall_ns": 2}});
    result
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    json!({"case": case, "family": family, "revision": revision, "pair": 0, "status": "passed", "result": result})
}

#[test]
fn distribution_matches_python_statistics() {
    let value = distribution(&[40, 10, 30, 20]);
    assert_eq!(value["median"], json!(25.0));
    assert_eq!(value["p95"], 40);
    assert_eq!(value["minimum"], 10);
    let stdev = value["stdev"].as_f64().unwrap();
    assert!((stdev - 12.909_944_487_358_056).abs() < 1e-9);
    let odd = distribution(&[3, 1, 2]);
    assert_eq!(odd["median"], json!(2));
    assert_eq!(distribution(&[7])["stdev"], Value::Null);
    assert_eq!(distribution(&[]), Value::Null);
}

#[test]
fn summary_groups_comparable_walls_per_family() {
    let records = vec![
        record("bulk-a", "bulk", "baseline", &[100, 7], json!({})),
        record("bulk-a", "bulk", "candidate", &[60, 7], json!({})),
        record(
            "idle-x",
            "idle",
            "candidate",
            &[1, 2, 3, 9],
            json!({"idle_sample_indices": [1, 2]}),
        ),
        record(
            "conflict-host-wins",
            "conflict",
            "candidate",
            &[5, 8, 9],
            json!({"conflict_convergence": phase(&[1], &[5, 8, 9])}),
        ),
        record(
            "recovery-yield",
            "recovery",
            "instrumented-candidate",
            &[5, 9],
            json!({}),
        ),
        json!({"case": "bulk-a", "revision": "candidate", "status": "failed"}),
    ];
    let summary = summarize(&records).unwrap();
    assert_eq!(summary["bulk-a"]["baseline"]["median"], 100);
    assert_eq!(summary["bulk-a"]["candidate"]["count"], 1);
    assert_eq!(summary["idle-x"]["candidate"]["count"], 2);
    assert_eq!(summary["conflict-host-wins"]["candidate"]["median"], 8);
    assert!(summary.get("recovery-yield").is_none());
}

#[test]
fn summary_refuses_phases_that_disagree_with_samples() {
    let mut bad = record("bulk-a", "bulk", "candidate", &[100, 7], json!({}));
    bad["result"]["initial_convergence"]["sync_wall_ns"] = json!(99);
    assert!(summarize(&[bad]).is_err());
    let mut duplicate = record(
        "idle-x",
        "idle",
        "candidate",
        &[1, 2],
        json!({"idle_sample_indices": [0, 0]}),
    );
    assert!(summarize(std::slice::from_mut(&mut duplicate)).is_err());
}

#[test]
fn completion_lines_and_compaction() {
    let line = completion_line(
        &json!({"case": "c", "revision": "candidate", "pair": 1, "status": "failed",
        "case_elapsed_ns": 2_500_000_000u64, "error": "boom"}),
    );
    assert_eq!(
        line,
        "Benchmark completed c: candidate, pair 2: failed in 2.5s including cleanup error=\"boom\""
    );
    let compacted = compact(json!({"hello": 1, "config": 2, "final_status": 3, "samples": []}));
    assert_eq!(compacted, json!({"samples": []}));
    let detail = completed_diagnostics(
        &json!({"generation_ns": 4, "initial_convergence": {"sync_wall_ns": 1, "oracle_wall_ns": 2, "total_wall_ns": 3},
        "post_reopen_validation": {"sync_wall_ns": 1, "oracle_wall_ns": 2}}),
    );
    assert_eq!(detail["schema"], "completed-phases-v1");
    assert!(detail.get("post_reopen_validation").is_none());
    assert_eq!(completed_diagnostics(&json!({})), json!({}));
}

fn observation(started: u64, finished: u64) -> Value {
    let mut sizes = vec![0u64; 32];
    sizes[0] = started;
    json!({"schema": 1, "type": "batch-timing", "role": "coordinator", "pid": 10, "proc_starttime": 5,
        "instance": "3f2b8f4e-8c1a-4d4b-9a3e-1c2d3e4f5a6b", "attachment": null, "sequence": 2, "snapshot_start_ns": 100,
        "dropped": 0, "error": null, "snapshot": {"schema": 1, "started_batches": started, "finished_batches": finished,
        "active_batches": started - finished, "returned_success_batches": finished, "prepared_batches": finished,
        "single_slot_batches": 0, "batch_wall_ns": 10, "unattributed_wall_ns": 10, "saturated": false,
        "phases": {"preflight_ns": 0, "reserve_ns": 0, "prepare_ns": 0, "flush_ns": 0, "publish_ns": 0, "parent_finish_ns": 0, "fallback_ns": 0, "error_parent_ns": 0},
        "file_flushes": {"calls": 1, "returned_errors": 0, "unwinds": 0, "wall_ns_sum": 1},
        "admissions": {"concurrent": 0, "one_file": 0, "busy": 0, "spawn_failed": 0}, "declared_batch_sizes": sizes}})
}

#[test]
fn batch_observations_must_be_consistent() {
    validate_batch_observation(&observation(2, 2), Some(1000)).unwrap();
    assert!(validate_batch_observation(&observation(2, 2), Some(50)).is_err());
    let mut wrong = observation(2, 2);
    wrong["snapshot"]["batch_wall_ns"] = json!(11);
    assert!(validate_batch_observation(&wrong, None).is_err());
    let mut version = observation(1, 1);
    version["instance"] = json!("3f2b8f4e-8c1a-1d4b-9a3e-1c2d3e4f5a6b");
    assert!(validate_batch_observation(&version, None).is_err());
    assert_eq!(
        batch_counters(&observation(2, 1)["snapshot"]).len(),
        7 + 8 + 4 + 4 + 32
    );
}

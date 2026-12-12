use super::*;
use snapshot::Completed;
use std::panic::{AssertUnwindSafe, catch_unwind};

fn completed() -> Completed {
    Completed {
        wall_ns: 100,
        phases: [5, 5, 10, 40, 10, 10, 0, 0],
        file_flushes: FileFlushes {
            calls: 2,
            returned_errors: 0,
            unwinds: 0,
            wall_ns_sum: 70,
        },
        selection: Some(Selection::Concurrent),
        lanes: 2,
        path: 1,
        success: true,
        saturated: false,
    }
}

#[test]
fn completed_batches_keep_parallel_sum_separate_from_wall_and_fallback() {
    let mut snapshot = Snapshot::default();
    snapshot.begin(2);
    assert!(!snapshot.finish(completed()));
    snapshot.begin(3);
    let mut fallback = completed();
    fallback.phases = [5, 5, 0, 0, 0, 0, 60, 20];
    fallback.file_flushes = FileFlushes::default();
    fallback.selection = None;
    fallback.lanes = 0;
    fallback.path = 2;
    fallback.success = false;
    assert!(!snapshot.finish(fallback));
    assert_eq!(snapshot.schema, 2);
    assert_eq!(snapshot.started_batches, 2);
    assert_eq!(snapshot.finished_batches, 2);
    assert_eq!(snapshot.active_batches, 0);
    assert_eq!(snapshot.returned_success_batches, 1);
    assert_eq!(
        (snapshot.prepared_batches, snapshot.single_slot_batches),
        (1, 1)
    );
    assert_eq!(
        (
            snapshot.declared_batch_sizes[1],
            snapshot.declared_batch_sizes[2]
        ),
        (1, 1)
    );
    assert_eq!(snapshot.batch_wall_ns, 200);
    assert_eq!(snapshot.unattributed_wall_ns, 30);
    assert_eq!(snapshot.phases.flush_ns, 40);
    assert_eq!(snapshot.file_flushes.wall_ns_sum, 70);
    assert_eq!(snapshot.file_flushes.calls, 2);
    assert_eq!(snapshot.phases.fallback_ns, 60);
    assert_eq!(snapshot.phases.error_parent_ns, 20);
    assert_eq!(snapshot.admissions.concurrent, 1);
    assert_eq!(snapshot.admitted_lanes, [0, 1, 0, 0]);
}

#[test]
fn disabled_and_poisoned_recording_do_not_panic_including_unwind_drop() {
    assert!(Recorder::with_store(None, 2).is_none());
    let store = Arc::new(Store::default());
    let recorder = Recorder::with_store(Some(store.clone()), 2).unwrap();
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            let _lock = store.totals.lock().unwrap();
            panic!("poison diagnostic state only");
        }))
        .is_err()
    );
    assert!(Recorder::with_store(Some(store.clone()), 2).is_none());
    assert!(catch_unwind(AssertUnwindSafe(|| drop(recorder))).is_ok());
    assert!(store.snapshot().is_err());
    let clean = Arc::new(Store::default());
    assert!(Recorder::with_store(Some(clean.clone()), 33).is_none());
    assert!(clean.snapshot().is_err());
}

#[test]
fn failed_calls_and_unwinds_preserve_partial_batches_and_active_counts() {
    let store = Arc::new(Store::default());
    let recorder = Recorder::with_store(Some(store.clone()), 2).unwrap();
    recorder.prepared();
    recorder.select(Selection::Concurrent, 2);
    assert_eq!(store.snapshot().unwrap().active_batches, 1);
    assert_eq!(store.snapshot().unwrap().finished_batches, 0);
    {
        let _phase = recorder.phase(Phase::Flush);
        recorder.file_flush(|| Ok(())).unwrap();
        assert_eq!(
            recorder
                .file_flush(|| Err(io::Error::from_raw_os_error(libc::EIO)))
                .unwrap_err()
                .raw_os_error(),
            Some(libc::EIO)
        );
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                let _ = recorder.file_flush(|| panic!("instrumented flush panic"));
            }))
            .is_err()
        );
    }
    drop(recorder);
    let snapshot = store.snapshot().unwrap();
    assert_eq!(snapshot.active_batches, 0);
    assert_eq!(snapshot.finished_batches, 1);
    assert_eq!(snapshot.returned_success_batches, 0);
    assert_eq!(snapshot.file_flushes.calls, 3);
    assert_eq!(snapshot.file_flushes.returned_errors, 1);
    assert_eq!(snapshot.file_flushes.unwinds, 1);
    assert!(snapshot.phases.flush_ns >= snapshot.file_flushes.wall_ns_sum);
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            let recorder = Recorder::with_store(Some(store.clone()), 1).unwrap();
            let _phase = recorder.phase(Phase::Prepare);
            panic!("unwind whole batch");
        }))
        .is_err()
    );
    let snapshot = store.snapshot().unwrap();
    assert_eq!(snapshot.finished_batches, 2);
    assert_eq!(snapshot.active_batches, 0);
    assert_eq!(snapshot.returned_success_batches, 0);
}

#[test]
fn counters_saturate_and_impossible_wall_accounting_is_rejected() {
    let mut snapshot = Snapshot::default();
    snapshot.begin(2);
    snapshot.file_flushes.calls = u64::MAX - 1;
    assert!(!snapshot.finish(completed()));
    assert_eq!(snapshot.file_flushes.calls, u64::MAX);
    assert!(snapshot.saturated);
    let mut snapshot = Snapshot::default();
    snapshot.begin(2);
    let mut impossible = completed();
    impossible.wall_ns = 1;
    assert!(snapshot.finish(impossible));
}

#[test]
fn admissions_record_actual_lanes_including_partial_spawn_failure() {
    let mut snapshot = Snapshot::default();
    for lanes in 1..=4 {
        snapshot.begin(32);
        let mut done = completed();
        done.lanes = lanes;
        done.selection = Some(if lanes == 4 {
            Selection::Concurrent
        } else {
            Selection::SpawnFailed
        });
        assert!(!snapshot.finish(done));
    }
    assert_eq!(snapshot.admitted_lanes, [1, 1, 1, 1]);
    assert_eq!(snapshot.admissions.spawn_failed, 3);
    assert_eq!(snapshot.admissions.concurrent, 1);
    for lanes in [0, 5] {
        let (recorder, totals) = isolated(32);
        recorder.select(Selection::Concurrent, lanes);
        drop(recorder);
        assert!(totals().is_err());
    }
}

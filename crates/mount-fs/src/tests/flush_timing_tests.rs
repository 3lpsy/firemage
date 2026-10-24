use super::*;
use crate::benchmark_timing::{Phase, isolated};

#[test]
fn timed_parallel_runner_preserves_results_and_actual_call_counts() {
    for failure in ["none", "io", "panic"] {
        let (_root, batch) = prepared_files(2);
        let gate = AtomicBool::new(false);
        let meet = Meet::default();
        let (timing, snapshot) = isolated(2);
        timing.prepared();
        let result = {
            let _phase = timing.phase(Phase::Flush);
            super::super::prepared_with_admission(
                &batch,
                None,
                &|index, fd| {
                    meet.both()?;
                    if index == 1 {
                        match failure {
                            "io" => return Err(io::Error::from_raw_os_error(libc::EIO)),
                            "panic" => panic!("timed helper panic"),
                            _ => (),
                        }
                    }
                    crate::sys::sync(fd)
                },
                Admission::new(&gate),
                Some(&timing),
            )
        };
        match failure {
            "none" => {
                assert_eq!(result.unwrap(), Mode::Concurrent { lanes: 2 });
                timing.succeeded();
            }
            "io" => assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::EIO)),
            _ => assert!(result.unwrap_err().to_string().contains("flush panicked")),
        }
        assert!(!gate.load(Ordering::Acquire));
        assert_eq!(snapshot().unwrap().finished_batches, 0);
        drop(timing);
        let snapshot = snapshot().unwrap();
        assert_eq!(snapshot.active_batches, 0);
        assert_eq!(snapshot.finished_batches, 1);
        assert_eq!(
            snapshot.returned_success_batches,
            u64::from(failure == "none")
        );
        assert_eq!(snapshot.file_flushes.calls, 2);
        assert_eq!(
            snapshot.file_flushes.returned_errors,
            u64::from(failure == "io")
        );
        assert_eq!(snapshot.file_flushes.unwinds, u64::from(failure == "panic"));
        assert_eq!(snapshot.admissions.concurrent, 1);
        assert_eq!(snapshot.admitted_lanes, [0, 1, 0, 0]);
    }
}

#[test]
fn timed_serial_selection_distinguishes_one_file_busy_and_spawn_failure() {
    for reason in ["one", "busy", "spawn"] {
        let count = if reason == "one" { 1 } else { 2 };
        let gate = AtomicBool::new(reason == "busy");
        let (timing, snapshot) = isolated(count);
        let mode = super::super::run(
            count,
            Work {
                checkpoint: &|| Ok(()),
                flush: &|_| Ok(()),
            },
            Admission {
                gate: &gate,
                spawn_error: (reason == "spawn").then_some((0, libc::EAGAIN)),
            },
            Some(&timing),
        )
        .unwrap();
        assert_eq!(mode, Mode::Serial);
        drop(timing);
        let snapshot = snapshot().unwrap();
        assert_eq!(snapshot.admissions.one_file, u64::from(reason == "one"));
        assert_eq!(snapshot.admissions.busy, u64::from(reason == "busy"));
        assert_eq!(
            snapshot.admissions.spawn_failed,
            u64::from(reason == "spawn")
        );
        assert_eq!(snapshot.admissions.concurrent, 0);
        assert_eq!(snapshot.admitted_lanes, [1, 0, 0, 0]);
    }
}

#[test]
fn partial_spawn_failure_records_admitted_lanes_without_replay() {
    for attempt in 0..3 {
        let gate = AtomicBool::new(false);
        let calls = AtomicUsize::new(0);
        let (timing, snapshot) = isolated(32);
        timing.prepared();
        let mode = super::super::run(
            32,
            Work {
                checkpoint: &|| Ok(()),
                flush: &|_| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            },
            Admission {
                gate: &gate,
                spawn_error: Some((attempt, libc::EAGAIN)),
            },
            Some(&timing),
        )
        .unwrap();
        assert_eq!(
            mode,
            if attempt == 0 {
                Mode::Serial
            } else {
                Mode::Concurrent { lanes: attempt + 1 }
            }
        );
        assert_eq!(calls.load(Ordering::SeqCst), 32);
        assert!(!gate.load(Ordering::Acquire));
        drop(timing);
        let snapshot = snapshot().unwrap();
        assert_eq!(snapshot.admissions.spawn_failed, 1);
        assert_eq!(snapshot.admissions.concurrent, 0);
        assert_eq!(
            snapshot.admitted_lanes,
            std::array::from_fn(|index| u64::from(index == attempt))
        );
    }
}

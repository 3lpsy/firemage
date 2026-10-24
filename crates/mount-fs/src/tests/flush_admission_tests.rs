use super::*;
use std::collections::HashMap;

#[test]
fn bounded_lane_ranges_cover_small_uneven_and_full_batches_once() {
    for count in [1usize, 2, 3, 7, 32] {
        let lanes = count.min(4);
        let gate = AtomicBool::new(false);
        let meet = Meet::default();
        let calls = Mutex::new(HashMap::<thread::ThreadId, Vec<usize>>::new());
        let caller = thread::current().id();
        let mode = run(
            count,
            Work {
                checkpoint: &|| Ok(()),
                flush: &|index| {
                    let first = {
                        let mut calls = calls.lock().unwrap();
                        let entries = calls.entry(thread::current().id()).or_default();
                        entries.push(index);
                        entries.len() == 1
                    };
                    if first {
                        meet.lanes(lanes)?;
                    }
                    Ok(())
                },
            },
            Admission::new(&gate),
        )
        .unwrap();
        assert_eq!(
            mode,
            if count == 1 {
                Mode::Serial
            } else {
                Mode::Concurrent { lanes }
            }
        );
        assert!(!gate.load(Ordering::Acquire));
        let calls = calls.into_inner().unwrap();
        assert_eq!(calls.len(), lanes);
        let mut indices: Vec<_> = calls.values().flatten().copied().collect();
        indices.sort_unstable();
        assert_eq!(indices, (0..count).collect::<Vec<_>>());
        let smallest = calls.values().map(Vec::len).min().unwrap();
        let largest = calls.values().map(Vec::len).max().unwrap();
        assert!(largest - smallest <= 1);
        assert_eq!(calls[&caller][0], 0);
        for indices in calls.values() {
            assert!(indices.windows(2).all(|pair| pair[1] == pair[0] + 1));
        }
    }
}

#[test]
fn each_spawn_failure_leaves_only_the_unassigned_prefix_for_the_caller() {
    for attempt in 0..3 {
        let gate = AtomicBool::new(false);
        let meet = Meet::default();
        let calls = Mutex::new(HashMap::<thread::ThreadId, Vec<usize>>::new());
        let caller = thread::current().id();
        let lanes = attempt + 1;
        let mode = run(
            32,
            Work {
                checkpoint: &|| Ok(()),
                flush: &|index| {
                    let first = {
                        let mut calls = calls.lock().unwrap();
                        let entries = calls.entry(thread::current().id()).or_default();
                        entries.push(index);
                        entries.len() == 1
                    };
                    if first {
                        meet.lanes(lanes)?;
                    }
                    Ok(())
                },
            },
            Admission {
                gate: &gate,
                spawn_error: Some((attempt, libc::EAGAIN)),
            },
        )
        .unwrap();
        assert_eq!(
            mode,
            if attempt == 0 {
                Mode::Serial
            } else {
                Mode::Concurrent { lanes }
            }
        );
        assert!(!gate.load(Ordering::Acquire));
        let calls = calls.into_inner().unwrap();
        assert_eq!(calls.len(), lanes);
        assert_eq!(calls[&caller], (0..32 - attempt * 8).collect::<Vec<_>>());
        let mut indices: Vec<_> = calls.values().flatten().copied().collect();
        indices.sort_unstable();
        assert_eq!(indices, (0..32).collect::<Vec<_>>());
        for (tid, indices) in calls {
            if tid != caller {
                assert_eq!(indices.len(), 8);
                assert_eq!(indices, (indices[0]..indices[0] + 8).collect::<Vec<_>>());
            }
        }
    }
}

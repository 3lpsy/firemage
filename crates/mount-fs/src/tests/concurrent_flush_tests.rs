use super::*;
use firemage_mount_sync::{
    EndpointErrorKind, WorkInterruption, endpoint_error_kind, work_interruption,
    work_interruption_kind,
};
use firemage_mount_types::Limits;
use std::{
    io::Write,
    sync::{Condvar, Mutex, atomic::AtomicUsize},
    time::Duration,
};

fn run(count: usize, work: Work<'_>, admission: Admission<'_>) -> io::Result<Mode> {
    super::run(
        count,
        work,
        admission,
        #[cfg(feature = "benchmark-faults")]
        None,
    )
}
fn prepared_with_admission(
    batch: &PreparedBatch,
    context: Option<&OperationContext>,
    flush: &(dyn Fn(usize, i32) -> io::Result<()> + Sync),
    admission: Admission<'_>,
) -> io::Result<Mode> {
    super::prepared_with_admission(
        batch,
        context,
        flush,
        admission,
        #[cfg(feature = "benchmark-faults")]
        None,
    )
}

#[derive(Default)]
struct Meet {
    arrived: Mutex<usize>,
    changed: Condvar,
}
impl Meet {
    fn both(&self) -> io::Result<()> {
        self.lanes(2)
    }
    fn lanes(&self, count: usize) -> io::Result<()> {
        let mut arrived = self.arrived.lock().unwrap();
        *arrived += 1;
        self.changed.notify_all();
        let (arrived, _) = self
            .changed
            .wait_timeout_while(arrived, Duration::from_secs(3), |n| *n < count)
            .unwrap();
        if *arrived < count {
            return Err(io::Error::other("flush lanes did not overlap"));
        }
        Ok(())
    }
}

fn prepared_files(count: usize) -> (tempfile::TempDir, PreparedBatch) {
    let root = tempfile::tempdir().unwrap();
    let parent = std::fs::File::open(root.path()).unwrap();
    let mut batch = PreparedBatch::reserve(parent.as_raw_fd(), count)
        .unwrap()
        .unwrap();
    for file in &mut batch.files {
        file.file.write_all(b"data").unwrap();
        use sha2::Digest;
        file.version = Some((
            crate::sys::stat(file.file.as_raw_fd()).unwrap(),
            sha2::Sha256::digest(b"data").into(),
        ));
    }
    (root, batch)
}

#[test]
fn helper_overlaps_borrowed_file_flushes_and_shared_gate_caps_nested_work() {
    let (_root, batch) = prepared_files(4);
    let gate = AtomicBool::new(false);
    let meet = Meet::default();
    let calls = Mutex::new(Vec::new());
    let nested_mode = Mutex::new(None);
    let caller = thread::current().id();
    let mode = prepared_with_admission(
        &batch,
        None,
        &|index, fd| {
            calls.lock().unwrap().push((index, thread::current().id()));
            if index == 0 {
                let nested = run(
                    2,
                    Work {
                        checkpoint: &|| Ok(()),
                        flush: &|_| {
                            if thread::current().id() != caller {
                                return Err(io::Error::other("nested work started another helper"));
                            }
                            Ok(())
                        },
                    },
                    Admission::new(&gate),
                )?;
                *nested_mode.lock().unwrap() = Some(nested);
            }
            meet.lanes(4)?;
            crate::sys::sync(fd)
        },
        Admission::new(&gate),
    )
    .unwrap();
    assert_eq!(mode, Mode::Concurrent { lanes: 4 });
    assert_eq!(*nested_mode.lock().unwrap(), Some(Mode::Serial));
    assert!(!gate.load(Ordering::Acquire));
    let mut calls = calls.into_inner().unwrap();
    calls.sort_by_key(|&(index, _)| index);
    assert_eq!(
        calls.iter().map(|&(i, _)| i).collect::<Vec<_>>(),
        [0, 1, 2, 3]
    );
    assert_eq!(calls[0].1, caller);
    let threads: std::collections::HashSet<_> = calls.iter().map(|call| call.1).collect();
    assert_eq!(threads.len(), 4);
    assert_eq!(
        prepared_with_admission(
            &batch,
            None,
            &|_, fd| crate::sys::sync(fd),
            Admission::new(&gate)
        )
        .unwrap(),
        Mode::Concurrent { lanes: 4 }
    );
}

#[test]
fn captured_errors_keep_type_and_original_index_over_peer_cancellation() {
    for case in ["two-io", "changed", "eintr", "interruptions"] {
        let gate = AtomicBool::new(false);
        let meet = Meet::default();
        let calls = AtomicUsize::new(0);
        let error = run(
            4,
            Work {
                checkpoint: &|| Ok(()),
                flush: &|index| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    meet.lanes(4)?;
                    Err(match (case, index) {
                        ("two-io", 0) => io::Error::from_raw_os_error(libc::EIO),
                        ("two-io", _) => io::Error::from_raw_os_error(libc::ENOSPC),
                        ("changed", 2) => firemage_mount_sync::changed("prepared version"),
                        ("eintr", 2) => io::Error::from_raw_os_error(libc::EINTR),
                        ("interruptions", 2) => {
                            work_interruption(WorkInterruption::BudgetExhausted)
                        }
                        _ => work_interruption(WorkInterruption::Canceled),
                    })
                },
            },
            Admission::new(&gate),
        )
        .unwrap_err();
        assert_eq!(
            calls.load(Ordering::SeqCst),
            4,
            "no replay or remaining slots"
        );
        match case {
            "two-io" => assert_eq!(error.raw_os_error(), Some(libc::EIO)),
            "changed" => assert_eq!(
                endpoint_error_kind(&error),
                Some(EndpointErrorKind::Changed)
            ),
            "eintr" => assert_eq!(error.raw_os_error(), Some(libc::EINTR)),
            _ => assert_eq!(
                work_interruption_kind(&error),
                Some(WorkInterruption::Canceled)
            ),
        }
        assert!(!gate.load(Ordering::Acquire));
    }
}

#[test]
fn post_fsync_version_failure_precedes_cancellation_and_preserves_fsync_error() {
    for fsync_error in [false, true] {
        let (_root, batch) = prepared_files(2);
        let context = OperationContext::new(&Limits::default(), None).unwrap();
        let meet = Meet::default();
        let calls = AtomicUsize::new(0);
        let gate = AtomicBool::new(false);
        let error = prepared_with_admission(
            &batch,
            Some(&context),
            &|index, fd| {
                crate::sys::sync(fd)?;
                calls.fetch_add(1, Ordering::SeqCst);
                meet.both()?;
                if index == 0 {
                    context.cancel();
                } else {
                    crate::sys::cvt(unsafe { libc::ftruncate(fd, 9) })?;
                    if fsync_error {
                        return Err(io::Error::from_raw_os_error(libc::EIO));
                    }
                }
                Ok(())
            },
            Admission::new(&gate),
        )
        .unwrap_err();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        if fsync_error {
            assert_eq!(error.raw_os_error(), Some(libc::EIO));
        } else {
            assert_eq!(
                endpoint_error_kind(&error),
                Some(EndpointErrorKind::Changed)
            );
        }
        assert!(!gate.load(Ordering::Acquire));
    }
}

#[path = "flush_join_tests.rs"]
mod join;

#[path = "flush_admission_tests.rs"]
mod admission;

#[cfg(feature = "benchmark-faults")]
#[path = "flush_timing_tests.rs"]
mod timing;

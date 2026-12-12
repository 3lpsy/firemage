use super::*;
use std::sync::mpsc;

#[derive(Default)]
struct Pause {
    released: Mutex<bool>,
    changed: Condvar,
}
impl Pause {
    fn wait(&self) -> io::Result<()> {
        let (released, _) = self
            .changed
            .wait_timeout_while(self.released.lock().unwrap(), Duration::from_secs(3), |r| {
                !*r
            })
            .unwrap();
        if !*released {
            return Err(io::Error::other("test did not release the held flush"));
        }
        Ok(())
    }
    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.changed.notify_all();
    }
}

#[test]
fn caller_and_helper_failures_join_before_cleanup_or_permit_release() {
    for failing_index in [0, 3] {
        for failure in ["panic", "io", "cancel"] {
            let (root, mut batch) = prepared_files(4);
            let context = OperationContext::new(&Limits::default(), None).unwrap();
            let gate = AtomicBool::new(false);
            let meet = Meet::default();
            let pause = Pause::default();
            let calls = AtomicUsize::new(0);
            let held_exited = AtomicUsize::new(0);
            let (failed_tx, failed_rx) = mpsc::channel();
            let (held_tx, held_rx) = mpsc::channel();
            let (done_tx, done_rx) = mpsc::channel();
            thread::scope(|scope| {
                let worker = scope.spawn(|| {
                    let result = prepared_with_admission(
                        &batch,
                        Some(&context),
                        &|index, fd| {
                            calls.fetch_add(1, Ordering::SeqCst);
                            meet.lanes(4)?;
                            if index == failing_index {
                                failed_tx.send(()).unwrap();
                                match failure {
                                    "panic" => panic!("indexed flush panic"),
                                    "io" => return Err(io::Error::from_raw_os_error(libc::EIO)),
                                    _ => context.cancel(),
                                }
                            } else {
                                held_tx.send(()).unwrap();
                                pause.wait()?;
                                crate::sys::sync(fd)?;
                                held_exited.fetch_add(1, Ordering::Release);
                            }
                            Ok(())
                        },
                        Admission::new(&gate),
                    );
                    let cleanup = batch.cleanup();
                    done_tx.send((result, cleanup)).unwrap();
                });
                let reached = failed_rx.recv_timeout(Duration::from_secs(3)).is_ok()
                    && (0..3).all(|_| held_rx.recv_timeout(Duration::from_secs(3)).is_ok());
                let held_permit = gate.load(Ordering::Acquire);
                let premature = done_rx.recv_timeout(Duration::from_millis(30));
                let waited_for_join = matches!(premature, Err(mpsc::RecvTimeoutError::Timeout));
                pause.release();
                let completed = match premature {
                    Ok(completed) => Some(completed),
                    Err(_) => done_rx.recv_timeout(Duration::from_secs(3)).ok(),
                };
                worker.join().unwrap();
                assert!(reached);
                assert!(held_permit);
                assert!(waited_for_join);
                let (result, cleanup) = completed.expect("joined flush did not report");
                let error = result.unwrap_err();
                match failure {
                    "panic" => assert!(error.to_string().contains("flush panicked")),
                    "io" => assert_eq!(error.raw_os_error(), Some(libc::EIO)),
                    _ => assert_eq!(
                        work_interruption_kind(&error),
                        Some(WorkInterruption::Canceled)
                    ),
                }
                cleanup.unwrap();
            });
            assert_eq!(
                calls.load(Ordering::SeqCst),
                4,
                "successful spawn must never replay"
            );
            assert_eq!(held_exited.load(Ordering::Acquire), 3);
            assert!(!gate.load(Ordering::Acquire));
            assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
        }
    }
}

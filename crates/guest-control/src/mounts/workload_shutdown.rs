use super::shutdown_tasks as tasks;
use firemage_guest_workload::ShutdownAdmission as Admission;
use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

static INCOMPLETE: AtomicBool = AtomicBool::new(false);
pub(super) fn is_incomplete() -> bool {
    INCOMPLETE.load(Ordering::Relaxed)
}

fn warning(error: io::Error) {
    INCOMPLETE.store(true, Ordering::Relaxed);
    eprintln!("[firemage] shutdown workload drain incomplete: {error}");
}

pub(super) fn terminate(mut reap: impl FnMut() -> io::Result<()>) {
    eprintln!("[firemage] shutdown requested; terminating workload");
    let started = Instant::now();
    let grace = Instant::now() + Duration::from_secs(10);
    if let Err(error) = Admission::open().and_then(|admission| admission.publish()) {
        warning(error);
    }
    let sent =
        tasks::snapshot(grace).and_then(|members| tasks::signal(libc::SIGTERM, &members, grace));
    let admitted = sent.is_ok();
    if let Err(error) = sent {
        warning(error);
    }
    while admitted && Instant::now() < grace {
        if let Err(error) = reap() {
            warning(error);
            break;
        }
        match tasks::is_empty() {
            Ok(true) => break,
            Err(error) => {
                warning(error);
                break;
            }
            Ok(false) => {}
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // Freeze before the final drain also catches an admitted child that joins after the marker check.
    let deadline = Instant::now() + Duration::from_secs(2);
    if let Err(error) = tasks::freeze() {
        warning(error);
    }
    let mut fallback = false;
    match tasks::is_empty() {
        Ok(true) => {}
        _ => {
            eprintln!("[firemage] shutdown grace ended; killing remaining workload tasks");
            if tasks::kill().is_err() {
                fallback = true;
            }
        }
    }
    while Instant::now() < deadline {
        if fallback
            && let Err(error) = tasks::snapshot(deadline)
                .and_then(|members| tasks::signal(libc::SIGKILL, &members, deadline))
        {
            warning(error);
            fallback = false;
        }
        if let Err(error) = reap() {
            warning(error);
        }
        match tasks::is_empty().and_then(|empty| Ok(empty && tasks::is_frozen()?)) {
            Ok(true) => {
                eprintln!(
                    "[firemage] workload stopped after {} ms",
                    started.elapsed().as_millis()
                );
                return;
            }
            Err(error) => {
                warning(error);
                return;
            }
            Ok(false) => {}
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    warning(io::Error::new(
        io::ErrorKind::TimedOut,
        "workload tasks did not quiesce",
    ));
}

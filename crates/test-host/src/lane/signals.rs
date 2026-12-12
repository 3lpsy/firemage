//! Root-session stop requests. SIGTERM, SIGINT, SIGHUP, the end of the session's own budget, EOF
//! on the stdin lifeline the job account holds, or the death of the relaying `sudo` set a flag
//! that every wait checks, so cases end and disposal still runs.
#![allow(unsafe_code)]

use anyhow::ensure;
use std::{
    io::Read,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

static STOP: AtomicBool = AtomicBool::new(false);
static DEADLINE: OnceLock<Instant> = OnceLock::new();
/// The root session's first stdout line: this prefix and its pid, which is also its group.
pub const SESSION_PREFIX: &str = "firemage-test-host-session ";

extern "C" fn request_stop(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

/// Called first in the root session: requires root, leads a new process group the job side can
/// kill as a whole, announces its pid and arms every stop source.
pub fn begin_root_session(budget: Duration) -> anyhow::Result<()> {
    // SAFETY: plain libc calls; the handler only stores to an atomic, which is async-signal-safe.
    unsafe {
        ensure!(libc::geteuid() == 0, "the root session must run as root");
        libc::setpgid(0, 0);
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
        let handler = request_stop as extern "C" fn(libc::c_int);
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(signal, handler as libc::sighandler_t);
        }
        if libc::getppid() == 1 {
            request_stop(0);
        }
    }
    let _ = DEADLINE.set(Instant::now() + budget);
    println!("{SESSION_PREFIX}{}", std::process::id());
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin().lock().by_ref(), &mut std::io::sink());
        STOP.store(true, Ordering::SeqCst);
    });
    Ok(())
}

pub fn is_stop_requested() -> bool {
    STOP.load(Ordering::SeqCst)
        || DEADLINE
            .get()
            .is_some_and(|deadline| Instant::now() >= *deadline)
}

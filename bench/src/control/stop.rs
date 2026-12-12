#![allow(unsafe_code)]
use crate::error::{Failure, Kind, Outcome};
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::time::Instant;

static STOP: AtomicI32 = AtomicI32::new(0);
static CASE_DEADLINE: Mutex<Option<Instant>> = Mutex::new(None);
static CLEANUP: AtomicUsize = AtomicUsize::new(0);

/// Runs `body` as cleanup: stop signals and an expired case are noted but do not abort it.
pub fn cleanup<T>(body: impl FnOnce() -> T) -> T {
    CLEANUP.fetch_add(1, Ordering::SeqCst);
    let result = body();
    CLEANUP.fetch_sub(1, Ordering::SeqCst);
    result
}

extern "C" fn record(number: libc::c_int) {
    // Only the first stop request counts; later ones are part of the same shutdown.
    let _ = STOP.compare_exchange(0, number, Ordering::SeqCst, Ordering::SeqCst);
}

/// Turns SIGTERM and SIGINT into a polled stop flag; blocking steps poll it between bounded waits.
pub fn install_handlers() {
    for number in [libc::SIGTERM, libc::SIGINT] {
        // SAFETY: the handler only stores into an atomic, which is async-signal-safe.
        unsafe { libc::signal(number, record as *const () as libc::sighandler_t) };
    }
}

pub fn stop_signal() -> Option<i32> {
    match STOP.load(Ordering::SeqCst) {
        0 => None,
        number => Some(number),
    }
}

pub fn set_case_deadline(deadline: Instant) {
    *CASE_DEADLINE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = Some(deadline);
}

pub fn reset_case_expiry() {
    *CASE_DEADLINE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = None;
}

pub fn is_case_expired() -> bool {
    CASE_DEADLINE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .is_some_and(|deadline| Instant::now() >= deadline)
}

/// Fails with the stop signal first, then with an expired case alarm.
pub fn ensure_running() -> Outcome<()> {
    if CLEANUP.load(Ordering::SeqCst) > 0 {
        return Ok(());
    }
    if let Some(number) = stop_signal() {
        return Err(Failure::new(
            Kind::Stopped(number),
            format!("benchmark stopped by signal {number}"),
        ));
    }
    if is_case_expired() {
        return Err(Failure::timeout("benchmark case alarm expired"));
    }
    Ok(())
}

/// Seconds left before an operation's original deadline, or a timeout failure.
pub fn remaining(deadline: Instant) -> Outcome<f64> {
    let now = Instant::now();
    if now >= deadline {
        return Err(Failure::timeout(
            "operation exhausted its original deadline",
        ));
    }
    Ok((deadline - now).as_secs_f64())
}

/// Sleeps up to `seconds`, waking early for a stop signal or an expired case.
pub fn pause(seconds: f64) -> Outcome<()> {
    let deadline = Instant::now() + std::time::Duration::from_secs_f64(seconds.max(0.0));
    loop {
        ensure_running()?;
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(std::time::Duration::from_millis(100)));
    }
}

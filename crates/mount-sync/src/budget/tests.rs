use super::*;

#[test]
fn retries_share_actual_credit_and_never_reset_elapsed_time() {
    let limits = Limits::default();
    let context = OperationContext::new(&limits, None).unwrap();
    context.budget.lock().unwrap().clock =
        crate::budget_clock::Clock::Absolute(Instant::now() - Duration::from_secs(10));
    let deadline = context.deadline().unwrap();
    let work = ObservedWork {
        entries: 5000,
        bytes: limits.max_bytes_per_second * 2,
    };
    context.scoped("source").observe("scan", work).unwrap();
    assert_eq!(
        context.deadline().unwrap() - deadline,
        Duration::from_secs(9)
    );
    let known = context.deadline().unwrap();
    for _ in 0..3 {
        context.scoped("source").observe("scan", work).unwrap();
    }
    assert_eq!(context.deadline().unwrap(), known);
    context.scoped("guest").observe("scan", work).unwrap();
    assert_eq!(context.deadline().unwrap() - known, Duration::from_secs(9));
    context.cancel();
    assert_eq!(
        crate::work_interruption_kind(&context.checkpoint().unwrap_err()),
        Some(crate::WorkInterruption::Canceled)
    );
}

#[test]
fn caller_deadline_and_work_limits_cannot_be_extended_by_peer_reports() {
    let limits = Limits::default();
    let caller = Instant::now() + Duration::from_secs(5);
    let context = OperationContext::new(&limits, Some(caller)).unwrap();
    context
        .observe(
            "scan",
            ObservedWork {
                entries: limits.max_entries as u64,
                bytes: limits.max_total_bytes,
            },
        )
        .unwrap();
    assert_eq!(context.deadline().unwrap(), caller);
    assert!(
        context
            .observe(
                "oversize",
                ObservedWork {
                    entries: limits.max_entries as u64 + 1,
                    bytes: 0
                }
            )
            .is_err()
    );
}

fn set_elapsed(context: &OperationContext, seconds: u64, running: bool) {
    context.budget.lock().unwrap().clock = crate::budget_clock::Clock::Active {
        elapsed: Duration::from_secs(seconds),
        running: running.then(Instant::now),
    };
}

#[test]
fn active_elapsed_is_cumulative_shared_and_exhaustion_cannot_gain_credit() {
    let limits = Limits {
        max_bytes_per_second: 64 * 1024,
        ..Limits::default()
    };
    let context = OperationContext::active_server(&limits).unwrap();
    set_elapsed(&context, 20, true);
    context.pause().unwrap();
    context.pause().unwrap();
    let deadline = context.deadline().unwrap();
    assert!(deadline.saturating_duration_since(Instant::now()).as_secs() <= 10);
    context.scoped("guest").resume().unwrap();
    context.resume().unwrap();
    context
        .observe(
            "file",
            ObservedWork {
                entries: 1,
                bytes: 1024 * 1024,
            },
        )
        .unwrap();
    assert_eq!(context.observed_work().unwrap().bytes, 1024 * 1024);
    set_elapsed(&context, 62, true);
    context.checkpoint().unwrap();
    set_elapsed(&context, 64, true);
    for result in [
        context.checkpoint(),
        context.pause(),
        context.resume(),
        context.observe(
            "late",
            ObservedWork {
                entries: 1,
                bytes: 1024 * 1024,
            },
        ),
    ] {
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
    }
    assert_eq!(context.observed_work().unwrap().bytes, 1024 * 1024);
}

#[test]
fn paused_cancellation_and_absolute_caller_contexts_cannot_resume() {
    let limits = Limits::default();
    let context = OperationContext::active_server(&limits).unwrap();
    context.pause().unwrap();
    context.cancel();
    assert_eq!(
        crate::work_interruption_kind(&context.resume().unwrap_err()),
        Some(crate::WorkInterruption::Canceled)
    );
    let absolute = OperationContext::new(&limits, None).unwrap();
    assert!(absolute.pause().is_err());
    assert!(absolute.resume().is_err());
    assert_eq!(absolute.observed_work().unwrap(), ObservedWork::default());
}

#[test]
fn pausing_checks_the_final_active_interval_before_freezing_it() {
    let context = OperationContext::active_server(&Limits::default()).unwrap();
    set_elapsed(&context, 30, true);
    assert_eq!(context.pause().unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert_eq!(
        context.checkpoint().unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    set_elapsed(&context, 30, false);
    assert_eq!(
        context.resume().unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
}

#[test]
fn multiple_active_intervals_exclude_idle_without_resetting_elapsed() {
    use crate::budget_clock::Clock;
    let start = Instant::now();
    let mut clock = Clock::Active {
        elapsed: Duration::ZERO,
        running: Some(start),
    };
    let allowance = Duration::from_secs(30);
    clock
        .pause(start + Duration::from_secs(10), allowance)
        .unwrap();
    clock
        .pause(start + Duration::from_secs(110), allowance)
        .unwrap();
    assert_eq!(
        clock
            .deadline(start + Duration::from_secs(110), allowance)
            .unwrap(),
        start + Duration::from_secs(130)
    );
    clock
        .resume(start + Duration::from_secs(110), allowance)
        .unwrap();
    clock
        .resume(start + Duration::from_secs(111), allowance)
        .unwrap();
    clock
        .pause(start + Duration::from_secs(125), allowance)
        .unwrap();
    clock
        .resume(start + Duration::from_secs(225), allowance)
        .unwrap();
    clock
        .ensure_budget(start + Duration::from_secs(229), allowance)
        .unwrap();
    assert_eq!(
        clock
            .pause(start + Duration::from_secs(230), allowance)
            .unwrap_err()
            .kind(),
        io::ErrorKind::TimedOut
    );
}

mod file;

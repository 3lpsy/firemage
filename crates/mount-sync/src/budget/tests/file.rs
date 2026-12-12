use super::super::*;
use crate::budget_clock::Clock;
use firemage_mount_types::{Entry, EntryKind, RelativePath};

fn path(index: u64) -> RelativePath {
    RelativePath::new(format!("file-{index}").into_bytes()).unwrap()
}

fn file(size: u64) -> Entry {
    Entry {
        kind: EntryKind::File {
            size,
            digest: [7; 32],
        },
        mode: 0o644,
        xattrs: Default::default(),
        hardlink: None,
        modified_ns: None,
    }
}

fn allowance(context: &OperationContext) -> Duration {
    context.budget.lock().unwrap().allowance().unwrap()
}

fn reject_unchanged(context: &OperationContext, operation: impl FnOnce() -> io::Result<()>) {
    let snapshot = || {
        let budget = context.budget.lock().unwrap();
        (budget.total, budget.durable_files, budget.credit.clone())
    };
    let before = snapshot();
    assert!(operation().is_err());
    assert_eq!(snapshot(), before);
}

#[test]
fn ordinary_apply_credit_is_exact_scoped_and_monotonic_across_retries() {
    let context = OperationContext::new(&Limits::default(), None).unwrap();
    let entry = file(0);
    let guest = context.scoped("guest");
    guest.observe_entry("apply", &path(0), &entry).unwrap();
    assert_eq!(allowance(&context), Duration::from_millis(31_010));
    let deadline = context.deadline().unwrap();
    for _ in 0..3 {
        guest.observe_entry("apply", &path(0), &entry).unwrap();
    }
    let key = context
        .budget
        .lock()
        .unwrap()
        .credit
        .keys()
        .next()
        .unwrap()
        .clone();
    guest
        .observe(key.strip_prefix("guest:").unwrap(), ObservedWork::default())
        .unwrap();
    guest.observe_entry("apply", &path(0), &entry).unwrap();
    assert_eq!(context.deadline().unwrap(), deadline);
    assert_eq!(
        context.observed_work().unwrap(),
        ObservedWork {
            entries: 1,
            bytes: 0
        }
    );
    context
        .scoped("source")
        .observe_entry("apply", &path(0), &entry)
        .unwrap();
    assert_eq!(allowance(&context), Duration::from_millis(31_020));
    assert_eq!(context.budget.lock().unwrap().durable_files, 2);
}

#[test]
fn only_ordinary_file_applies_add_durability_time() {
    let context = OperationContext::new(&Limits::default(), None).unwrap();
    for phase in ["read", "capture", "scan"] {
        context.observe_entry(phase, &path(0), &file(1024)).unwrap();
    }
    let mut entry = file(1024);
    entry.hardlink = Some(path(0));
    context.observe_entry("apply", &path(1), &entry).unwrap();
    entry.hardlink = None;
    entry.kind = EntryKind::Directory;
    context.observe_entry("apply", &path(2), &entry).unwrap();
    entry.kind = EntryKind::Symlink {
        target: b"file-0".to_vec(),
    };
    context.observe_entry("apply", &path(3), &entry).unwrap();
    assert_eq!(context.budget.lock().unwrap().durable_files, 0);
    assert_eq!(allowance(&context), Duration::from_secs(32));
}

#[test]
fn invalid_entries_and_existing_limits_reject_without_any_credit_change() {
    let limits = Limits {
        max_entries: 1,
        max_file_bytes: 1024,
        max_total_bytes: 1024,
        ..Limits::default()
    };
    let context = OperationContext::new(&limits, None).unwrap();
    for entry in [
        file(1025),
        Entry {
            mode: 0o4644,
            ..file(1)
        },
        Entry {
            hardlink: Some(path(0)),
            ..file(1)
        },
    ] {
        reject_unchanged(&context, || {
            context.observe_entry("apply", &path(0), &entry)
        });
    }
    for index in 0..limits.max_entries * 4 + 32 {
        context
            .observe(&format!("key-{index}"), ObservedWork::default())
            .unwrap();
    }
    reject_unchanged(&context, || {
        context.observe_entry("apply", &path(0), &file(1))
    });

    let aggregate = OperationContext::new(&limits, None).unwrap();
    for index in 0..8 {
        aggregate
            .observe(
                &format!("key-{index}"),
                ObservedWork {
                    entries: 1,
                    bytes: 1024,
                },
            )
            .unwrap();
    }
    reject_unchanged(&aggregate, || {
        aggregate.observe_entry("apply", &path(0), &file(1))
    });
}

#[test]
fn empty_guest_active_budget_covers_many_small_durable_writes_without_renewal() {
    let context = OperationContext::active_server(&Limits::default()).unwrap();
    let entry = file(1024);
    for index in 0..5000 {
        context.budget.lock().unwrap().clock = Clock::Active {
            elapsed: Duration::from_millis(index * 8),
            running: None,
        };
        context
            .observe_entry("apply", &path(index), &entry)
            .unwrap();
        context
            .observe_entry("apply", &path(index), &entry)
            .unwrap();
    }
    assert_eq!(
        context.observed_work().unwrap(),
        ObservedWork {
            entries: 5000,
            bytes: 5000 * 1024
        }
    );
    assert_eq!(allowance(&context), Duration::from_secs(86));
    context.budget.lock().unwrap().clock = Clock::Active {
        elapsed: Duration::from_secs(40),
        running: None,
    };
    context.checkpoint().unwrap();
    context.resume().unwrap();
    context.pause().unwrap();
    assert_eq!(allowance(&context), Duration::from_secs(86));

    context.budget.lock().unwrap().clock = Clock::Active {
        elapsed: Duration::from_secs(86),
        running: None,
    };
    reject_unchanged(&context, || {
        context.observe_entry("apply", &path(5000), &entry)
    });
    assert_eq!(
        crate::work_interruption_kind(&context.resume().unwrap_err()),
        Some(crate::WorkInterruption::BudgetExhausted)
    );
}

#[test]
fn durable_credit_preserves_caller_deadline_cancellation_and_yield_request() {
    let limits = Limits::default();
    let caller = Instant::now() + Duration::from_secs(5);
    let context = OperationContext::new(&limits, Some(caller)).unwrap();
    context
        .observe_entry("apply", &path(0), &file(1024))
        .unwrap();
    context.request_yield();
    assert!(context.is_yield_requested());
    assert_eq!(context.deadline().unwrap(), caller);
    context.budget.lock().unwrap().caller = Some(Instant::now() - Duration::from_secs(1));
    assert_eq!(
        crate::work_interruption_kind(&context.checkpoint().unwrap_err()),
        Some(crate::WorkInterruption::BudgetExhausted)
    );
    context.cancel();
    assert_eq!(
        crate::work_interruption_kind(&context.checkpoint().unwrap_err()),
        Some(crate::WorkInterruption::Canceled)
    );

    let active = OperationContext::active_server(&limits).unwrap();
    active.pause().unwrap();
    active.cancel();
    reject_unchanged(&active, || {
        active.observe_entry("apply", &path(0), &file(1024))
    });
}

#[test]
fn sdk_model_accounts_for_admitted_files_and_incremental_capture() {
    let limits = Limits {
        max_bytes_per_second: 16 * 1024 * 1024,
        ..Limits::default()
    };
    let context = OperationContext::new(&limits, None).unwrap();
    let mut budget = context.budget.lock().unwrap();
    budget.total = ObservedWork {
        entries: 326_400,
        bytes: 163_840_000,
    };
    budget.durable_files = 80_000;
    assert_eq!(budget.allowance().unwrap(), Duration::from_secs(1177));
    budget.total = ObservedWork {
        entries: 406_400,
        bytes: 245_760_000,
    };
    assert_eq!(budget.allowance().unwrap(), Duration::from_secs(1267));
    budget.durable_files = 0;
    assert_eq!(budget.allowance().unwrap(), Duration::from_secs(467));
}

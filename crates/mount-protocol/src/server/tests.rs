use super::*;
use firemage_mount_sync::ObservedWork;
use firemage_mount_types::{Entry, EntryKind, RelativePath};

fn operation() -> SyncOperation {
    SyncOperation {
        run_token: "11111111-1111-1111-1111-111111111111".into(),
        binding_generation: 1,
        operation_id: "22222222-2222-2222-2222-222222222222".into(),
    }
}

#[test]
fn standalone_controls_and_begin_leave_the_retained_pass_unchanged() {
    let limits = Limits::default();
    let pass = OperationContext::new(&limits, None).unwrap();
    let work = ObservedWork {
        entries: 1,
        bytes: 4096,
    };
    pass.observe("captured", work).unwrap();
    let deadline = pass.deadline().unwrap();
    pass.cancel();
    for request in [
        Request::IsDirty,
        Request::Barrier {
            action: BarrierAction::Ready,
        },
        Request::Barrier {
            action: BarrierAction::Freeze,
        },
        Request::Barrier {
            action: BarrierAction::Thaw,
        },
        Request::Barrier {
            action: BarrierAction::StatusFrozen,
        },
        Request::BeginSync {
            operation: operation(),
        },
    ] {
        let fresh = request_context(&request, &limits, Some(&pass)).unwrap();
        fresh.checkpoint().unwrap();
        assert_eq!(fresh.observed_work().unwrap(), ObservedWork::default());
        assert_eq!(pass.deadline().unwrap(), deadline);
        assert_eq!(pass.observed_work().unwrap(), work);
        assert!(pass.checkpoint().is_err());
    }
}

#[test]
fn all_data_requests_and_commit_report_retain_the_original_budget_and_cancellation() {
    let limits = Limits::default();
    let pass = OperationContext::new(&limits, None).unwrap();
    let work = ObservedWork {
        entries: 1,
        bytes: 4096,
    };
    pass.observe("captured", work).unwrap();
    let deadline = pass.deadline().unwrap();
    pass.cancel();
    let path = RelativePath::new(b"directory".to_vec()).unwrap();
    let entry = Entry {
        kind: EntryKind::Directory,
        mode: 0o755,
        xattrs: Default::default(),
        hardlink: None,
        modified_ns: None,
    };
    for request in [
        Request::Scan,
        Request::ScanCached,
        Request::ApplyBatch { entries: vec![] },
        Request::Read {
            path: path.clone(),
            expected: entry.clone(),
        },
        Request::Apply {
            path: path.clone(),
            expected: None,
            desired: entry.clone(),
        },
        Request::Remove {
            path,
            expected: entry,
        },
        Request::ReportCommitted {
            ticket: SyncTicket {
                operation: operation(),
                captured_flush_token: None,
            },
            revision: 1,
        },
    ] {
        let retained = request_context(&request, &limits, Some(&pass)).unwrap();
        assert_eq!(retained.deadline().unwrap(), deadline);
        assert_eq!(retained.observed_work().unwrap(), work);
        assert!(retained.checkpoint().is_err());
    }
    request_context(&Request::Scan, &limits, None)
        .unwrap()
        .checkpoint()
        .unwrap();
}

#[test]
fn managed_empty_guest_single_and_batch_share_deduplicated_durable_credit() {
    use crate::batch_test_support::{TestEndpoint, entries};

    let limits = Limits::default();
    let begin = Request::BeginSync {
        operation: operation(),
    };
    let pass = request_context(&begin, &limits, None).unwrap();
    let initial = pass.deadline().unwrap();
    let mut endpoint = TestEndpoint { reject: false };
    assert!(matches!(
        dispatch_empty_payload(begin, &pass, &limits, &mut endpoint),
        Response::SyncTicket { .. }
    ));
    assert!(matches!(
        dispatch_empty_payload(Request::Scan, &pass, &limits, &mut endpoint),
        Response::Done
    ));
    assert_eq!(pass.observed_work().unwrap(), ObservedWork::default());
    assert_eq!(pass.deadline().unwrap(), initial);

    let members = entries(0);
    let single = || Request::Apply {
        path: members[0].path.clone(),
        expected: None,
        desired: members[0].desired.clone(),
    };
    for _ in 0..2 {
        let retained = request_context(&single(), &limits, Some(&pass)).unwrap();
        assert!(matches!(
            dispatch_empty_payload(single(), &retained, &limits, &mut endpoint),
            Response::Applied { .. }
        ));
        assert_eq!(
            pass.deadline().unwrap() - initial,
            Duration::from_millis(1010)
        );
    }
    for _ in 0..2 {
        let batch = Request::ApplyBatch {
            entries: members.clone(),
        };
        let retained = request_context(&batch, &limits, Some(&pass)).unwrap();
        assert!(matches!(
            dispatch_empty_payload(batch, &retained, &limits, &mut endpoint),
            Response::BatchDone { count: 2, .. }
        ));
        assert_eq!(
            pass.deadline().unwrap() - initial,
            Duration::from_millis(1020)
        );
    }
    // The single-transfer adapter also keeps its existing generic apply work key.
    assert_eq!(
        pass.observed_work().unwrap(),
        ObservedWork {
            entries: 3,
            bytes: 0
        }
    );
    let standalone = request_context(&single(), &limits, None).unwrap();
    let separate = standalone.deadline().unwrap();
    dispatch_empty_payload(single(), &standalone, &limits, &mut endpoint);
    assert_eq!(
        standalone.deadline().unwrap() - separate,
        Duration::from_millis(1010)
    );
    assert_eq!(
        pass.deadline().unwrap() - initial,
        Duration::from_millis(1020)
    );
}

fn dispatch_empty_payload(
    request: Request,
    operation: &OperationContext,
    limits: &Limits,
    endpoint: &mut dyn Endpoint,
) -> Response {
    let count = match &request {
        Request::Apply { .. } => 1,
        Request::ApplyBatch { entries } => entries.len(),
        _ => 0,
    };
    let mut payload = Vec::new();
    for _ in 0..count {
        write_frame(&mut payload, 1, 7, Frame::End, limits.max_frame_bytes).unwrap();
    }
    let mut stream = DeadlineIo {
        inner: io::Cursor::new(payload),
        setter: None,
        timeout: None,
        deadline: None,
        context: Some(operation.clone()),
        failed: false,
        interrupted: None,
    };
    crate::server_dispatch::dispatch(
        &mut stream,
        endpoint,
        request,
        crate::server_dispatch::RequestContext {
            id: 1,
            epoch: 7,
            version: VERSION,
            limits,
        },
        &mut |_| Ok(false),
    )
    .unwrap()
}

mod binding;

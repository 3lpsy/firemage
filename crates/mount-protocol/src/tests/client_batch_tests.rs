use crate::{batch_test_support::*, frame::*, *};
use firemage_mount_sync::{Endpoint, OperationContext};
use firemage_mount_types::Limits;
use std::{io, os::unix::net::UnixStream, time::Duration};

#[test]
fn shared_barrier_evidence_is_recorded_only_after_complete_terminal_ack() {
    let (mut remote, thread) = running(false);
    let context = OperationContext::new(&Limits::default(), None).unwrap();
    remote.set_operation_context(Some(context.clone()));
    let outcome = remote.apply_batch(&entries(4), &mut Input::new(4)).unwrap();
    assert_eq!(outcome.entries.len(), 2);
    assert_eq!(outcome.parent_flushes, Some(1));
    assert_eq!(
        context
            .activity()
            .unwrap()
            .metrics
            .destination_batch_operations,
        2
    );
    assert_eq!(
        context
            .activity()
            .unwrap()
            .metrics
            .destination_batch_parent_flushes,
        1
    );
    assert!(remote.scan().unwrap().is_empty());
    drop(remote);
    assert!(thread.join().unwrap().is_err());
}

#[test]
fn lost_or_malformed_terminal_ack_poison_stream_without_batch_credit() {
    for failure in [
        "lost-terminal",
        "wrong-order",
        "wrong-count",
        "changed-after-prefix",
    ] {
        let (client, mut server) = UnixStream::pair().unwrap();
        socket_timeout(&server, Some(Duration::from_secs(3))).unwrap();
        let thread = std::thread::spawn(move || {
            hello(&mut server);
            let entries = payloads(&mut server);
            for (index, entry) in entries.into_iter().enumerate() {
                if failure == "changed-after-prefix" && index == 1 {
                    send(
                        &mut server,
                        1,
                        7,
                        &Response::Failure {
                            code: FailureCode::Changed,
                            message: "late error".into(),
                        },
                        MAX_CONTROL,
                    )
                    .unwrap();
                    return;
                }
                send(
                    &mut server,
                    1,
                    7,
                    &Response::BatchApplied {
                        index: if failure == "wrong-order" { 1 } else { index },
                        entry: entry.desired,
                    },
                    MAX_CONTROL,
                )
                .unwrap();
                if failure == "wrong-order" {
                    return;
                }
            }
            if failure == "wrong-count" {
                send(
                    &mut server,
                    1,
                    7,
                    &Response::BatchDone {
                        count: 1,
                        parent_flushes: Some(1),
                    },
                    MAX_CONTROL,
                )
                .unwrap();
            }
        });
        let mut remote = RemoteEndpoint::connect_with_timeout(
            client,
            "batch".into(),
            7,
            Limits::default(),
            socket_timeout,
        )
        .unwrap();
        let context = OperationContext::new(&Limits::default(), None).unwrap();
        remote.set_operation_context(Some(context.clone()));
        let error = remote
            .apply_batch(&entries(4), &mut Input::new(4))
            .unwrap_err();
        if failure == "lost-terminal" {
            assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
        }
        assert!(remote.is_dirty().is_err());
        assert_eq!(
            context
                .activity()
                .unwrap()
                .metrics
                .destination_batch_operations,
            0
        );
        thread.join().unwrap();
    }
}

#[test]
fn cancellation_between_payloads_is_terminal_even_before_next_reader() {
    let (mut remote, thread) = running(false);
    let context = OperationContext::new(&Limits::default(), None).unwrap();
    remote.set_operation_context(Some(context.clone()));
    let cancel = context.clone();
    let mut input = Input {
        bytes: vec![42; 4],
        after: Some(Box::new(move |index| {
            assert_eq!(index, 0);
            cancel.cancel();
        })),
    };
    assert!(remote.apply_batch(&entries(4), &mut input).is_err());
    remote.set_operation_context(None);
    assert!(remote.is_dirty().is_err());
    drop(remote);
    assert!(thread.join().unwrap().is_err());
}

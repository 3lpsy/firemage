use super::*;
use crate::control::Command;
use firemage_mount_types::{Direction, Limits};
use std::{io::Read, os::unix::net::UnixStream};

fn job(key: &str, command: Command) -> Job {
    Job {
        command,
        fd: None,
        operation: None,
        key: key.into(),
        timeout: None,
        admitted: Instant::now(),
        preemptible: true,
    }
}
fn queue() -> Mutex<Queue> {
    Mutex::new(Queue {
        jobs: VecDeque::new(),
        busy: false,
        stopped: false,
        canceled: Default::default(),
    })
}
fn active(actor: &ActorControl, id: &str, epoch: u64) -> OperationContext {
    let context = OperationContext::new(&Limits::default(), None).unwrap();
    actor.source_epoch.store(epoch, Ordering::Release);
    *actor.active.lock().unwrap() = Some(ActiveWork {
        key: "active".into(),
        context: context.clone(),
        preemptible: true,
        started: Instant::now(),
        attachment: Some(id.into()),
        source_epoch: epoch,
    });
    context
}

#[test]
fn full_data_queue_keeps_revocation_capacity_and_supersedes_only_retiring_binding() {
    let queue = queue();
    let actor = ActorControl::default();
    let context = active(&actor, "retiring", 1);
    let mut operations = BTreeMap::new();
    let (stream, mut peer) = UnixStream::pair().unwrap();
    peer.set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let mut attach = job(
        "attach",
        Command::Attach {
            id: "retiring".into(),
            generation: 1,
            binding: "binding".into(),
            epoch: 1,
            direction: Direction::Bidirectional,
        },
    );
    attach.fd = Some(stream.into());
    for pending in [
        attach,
        job(
            "sync",
            Command::Sync {
                id: "retiring".into(),
                restore: false,
            },
        ),
        job(
            "barrier",
            Command::Barrier {
                id: "retiring".into(),
                action: firemage_mount_protocol::BarrierAction::Ready,
            },
        ),
        job(
            "peer",
            Command::Sync {
                id: "peer".into(),
                restore: false,
            },
        ),
    ] {
        assert!(matches!(
            admit(&queue, &actor, &mut operations, pending, 4, false).unwrap(),
            Reply::Admitted { .. }
        ));
    }
    assert!(matches!(
        admit(
            &queue,
            &actor,
            &mut operations,
            job(
                "overflow",
                Command::Forget {
                    id: "unused".into()
                }
            ),
            4,
            false
        )
        .unwrap(),
        Reply::Deferred(crate::AdmissionReason::QueueFull)
    ));
    assert!(matches!(
        admit(
            &queue,
            &actor,
            &mut operations,
            job(
                "detach",
                Command::Detach {
                    id: "retiring".into()
                }
            ),
            4,
            true
        )
        .unwrap(),
        Reply::Admitted { .. }
    ));
    assert!(context.checkpoint().is_err());
    assert_eq!(
        peer.read(&mut [0; 1]).unwrap(),
        0,
        "superseded descriptor must close"
    );
    let queued: Vec<_> = queue
        .lock()
        .unwrap()
        .jobs
        .drain(..)
        .map(|job| job.key)
        .collect();
    assert_eq!(
        queued,
        ["detach", "peer"],
        "retired attach cannot execute after detach"
    );
    for key in ["attach", "sync", "barrier"] {
        assert!(matches!(
            &operations[key],
            Some(Reply::Deferred(crate::AdmissionReason::Revoked))
        ));
    }
    assert!(operations["peer"].is_none());
}

#[test]
fn pending_sync_is_typed_and_unrelated_revocation_only_yields_active_work() {
    let queue = queue();
    let actor = ActorControl::default();
    let context = active(&actor, "peer", 9);
    let mut operations = BTreeMap::new();
    admit(
        &queue,
        &actor,
        &mut operations,
        job(
            "one",
            Command::Sync {
                id: "pending".into(),
                restore: false,
            },
        ),
        2,
        false,
    )
    .unwrap();
    assert!(matches!(
        admit(
            &queue,
            &actor,
            &mut operations,
            job(
                "two",
                Command::Sync {
                    id: "pending".into(),
                    restore: false
                }
            ),
            2,
            false
        )
        .unwrap(),
        Reply::Deferred(crate::AdmissionReason::PendingSynchronization)
    ));
    admit(
        &queue,
        &actor,
        &mut operations,
        job(
            "detach",
            Command::Detach {
                id: "pending".into(),
            },
        ),
        2,
        true,
    )
    .unwrap();
    assert!(context.checkpoint().is_ok());
    assert!(context.is_yield_requested());
}

#[test]
fn source_revocation_retains_future_epoch_and_reserves_bounded_capacity() {
    let queue = queue();
    let actor = ActorControl::default();
    let context = active(&actor, "peer", 3);
    let mut operations = BTreeMap::new();
    for (key, epoch) in [("old", 3), ("future", 4)] {
        admit(
            &queue,
            &actor,
            &mut operations,
            job(
                key,
                Command::Source {
                    binding: "source".into(),
                    epoch,
                    identity: None,
                    rebind: false,
                },
            ),
            2,
            false,
        )
        .unwrap();
    }
    admit(
        &queue,
        &actor,
        &mut operations,
        job("disconnect", Command::DisconnectSource { epoch: 3 }),
        2,
        true,
    )
    .unwrap();
    assert!(context.checkpoint().is_err());
    assert_eq!(
        queue
            .lock()
            .unwrap()
            .jobs
            .iter()
            .map(|job| job.key.as_str())
            .collect::<Vec<_>>(),
        ["disconnect", "future"]
    );
    assert!(matches!(
        &operations["old"],
        Some(Reply::Deferred(crate::AdmissionReason::Revoked))
    ));
    for index in 0..5 {
        let reply = admit(
            &queue,
            &actor,
            &mut operations,
            job(
                &format!("revoke-{index}"),
                Command::Detach {
                    id: format!("binding-{index}"),
                },
            ),
            2,
            true,
        )
        .unwrap();
        assert!(matches!(reply, Reply::Admitted { .. }));
    }
    assert!(matches!(
        admit(
            &queue,
            &actor,
            &mut operations,
            job("bounded", Command::Detach { id: "last".into() }),
            2,
            true
        )
        .unwrap(),
        Reply::Deferred(crate::AdmissionReason::QueueFull)
    ));
}

#[test]
fn typed_deferred_roundtrip_does_not_poison_control_channel() {
    use std::{os::unix::net::UnixDatagram, sync::Arc};
    let (socket, peer) = UnixDatagram::pair().unwrap();
    let client = crate::WorkerClient {
        socket: Arc::new(Mutex::new(crate::client::Transport {
            socket,
            failed: false,
            fence: None,
        })),
    };
    let server = std::thread::spawn(move || {
        for reason in [
            crate::AdmissionReason::QueueFull,
            crate::AdmissionReason::PendingSynchronization,
        ] {
            let _: (Command, _) = crate::control::receive(&peer).unwrap();
            crate::control::send(&peer, &Reply::Deferred(reason), None).unwrap();
        }
        let _: (Command, _) = crate::control::receive(&peer).unwrap();
        crate::control::send(&peer, &Reply::Done, None).unwrap();
    });
    for _ in 0..2 {
        let error = match client.exchange(Command::Status, None) {
            Err(error) => error,
            Ok(_) => panic!("expected deferred"),
        };
        assert!(crate::is_admission_deferred(&error));
        assert!(!client.is_failed());
    }
    assert!(!crate::is_admission_deferred(&io::Error::other(
        "queue full"
    )));
    assert!(matches!(
        client.exchange(Command::Status, None).unwrap(),
        Reply::Done
    ));
    server.join().unwrap();
}

#[test]
fn stale_source_revocation_keeps_newer_active_and_queued_work() {
    let queue = queue();
    let actor = ActorControl::default();
    let context = active(&actor, "newer", 4);
    let mut operations = BTreeMap::new();
    admit(
        &queue,
        &actor,
        &mut operations,
        job(
            "sync",
            Command::Sync {
                id: "newer".into(),
                restore: false,
            },
        ),
        1,
        false,
    )
    .unwrap();
    admit(
        &queue,
        &actor,
        &mut operations,
        job("stale", Command::DisconnectSource { epoch: 3 }),
        1,
        true,
    )
    .unwrap();
    assert!(context.checkpoint().is_ok());
    assert!(operations["sync"].is_none());
    assert_eq!(queue.lock().unwrap().jobs.len(), 2);
}

#[test]
fn time_slice_yields_only_to_competing_work_and_keeps_blocking_work_intact() {
    for (attachments, queued, preemptible, elapsed, expected) in [
        (1, false, true, 31, false),
        (1, true, true, 31, true),
        (2, false, true, 31, true),
        (2, true, false, 31, false),
        (2, true, true, 1, false),
    ] {
        let queue = queue();
        let actor = ActorControl::default();
        let context = active(&actor, "vm", 1);
        {
            let mut current = actor.active.lock().unwrap();
            let current = current.as_mut().unwrap();
            current.started = Instant::now() - Duration::from_secs(elapsed);
            current.preemptible = preemptible;
        }
        if queued {
            queue.lock().unwrap().jobs.push_back(job(
                "forget",
                Command::Forget {
                    id: "unused".into(),
                },
            ));
        }
        yield_to_waiting_work(&queue, &actor, attachments);
        assert_eq!(context.is_yield_requested(), expected);
        assert!(context.checkpoint().is_ok());
    }
}

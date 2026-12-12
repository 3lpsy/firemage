use crate::{
    control::{self, Command, Reply},
    service::Service,
};
use std::{
    collections::{BTreeMap, VecDeque},
    io,
    os::unix::net::UnixDatagram,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

use crate::actor_state::*;

/// The pump owns no endpoint descriptors; all filesystem work stays on one actor.
pub(crate) fn run(socket: UnixDatagram, mut service: Service) -> io::Result<()> {
    let actor = Arc::new(ActorControl::default());
    actor
        .source_epoch
        .store(service.source_epoch, std::sync::atomic::Ordering::Release);
    service.actor = Some(actor.clone());
    let capacity = service.definition.limits.max_streams;
    let queue = Arc::new(Mutex::new(Queue {
        jobs: VecDeque::new(),
        busy: false,
        stopped: false,
        canceled: Default::default(),
    }));
    let (sender, completed) = mpsc::channel();
    let mut status = service.status();
    let data_queue = queue.clone();
    let data_actor = actor.clone();
    let _thread = std::thread::spawn(move || {
        crate::actor::data_loop(&mut service, data_queue, data_actor, sender)
    });
    let mut operations = BTreeMap::<String, Option<Reply>>::new();
    let mut sequence = 0u64;
    socket.set_read_timeout(Some(Duration::from_millis(100)))?;
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    loop {
        yield_to_waiting_work(&queue, &actor, status.attachments);
        loop {
            match completed.try_recv() {
                Ok(completion) => {
                    status = completion.status;
                    if completion.key != "periodic" && !completion.key.starts_with("retired/") {
                        operations.insert(completion.key, Some(completion.reply));
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err(io::Error::other("mount data actor exited"));
                }
            }
        }
        crate::retirement::filter_status(&mut status, &actor);
        let (command, fd) = match control::receive(&socket) {
            Ok(value) => value,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(error) => {
                stop(&queue, &actor);
                return Err(error);
            }
        };
        let reply = match command {
            Command::WatchDiagnostics { id, watch } if fd.is_none() => {
                match crate::diagnostic_watch::register(&actor, &status, id, watch) {
                    Ok(()) => Reply::Done,
                    Err(error) => Reply::Error(error.to_string()),
                }
            }
            Command::Status if fd.is_none() => {
                Reply::Status(Box::new(crate::diagnostics::active_status(&status, &actor)))
            }
            Command::PollSync { operation_id } if fd.is_none() => match operations
                .get(&operation_id)
            {
                Some(None) => Reply::Operation(None),
                Some(Some(Reply::Revision(revision))) => {
                    Reply::Operation(Some(SyncResult::Committed {
                        revision: *revision,
                    }))
                }
                Some(Some(Reply::Yielded)) => Reply::Operation(Some(SyncResult::Yielded)),
                Some(Some(Reply::Deferred(reason))) => {
                    Reply::Operation(Some(SyncResult::Deferred { reason: *reason }))
                }
                Some(Some(Reply::Error(message))) => Reply::Operation(Some(SyncResult::Failed {
                    failure: crate::WorkerFailure::invalid(message.clone()),
                })),
                Some(Some(Reply::Failed(failure))) => Reply::Operation(Some(SyncResult::Failed {
                    failure: failure.clone(),
                })),
                Some(Some(_)) => Reply::Error("invalid sync operation result".into()),
                None => Reply::Error("unknown mount sync operation".into()),
            },
            Command::PollResult { key } if fd.is_none() => match operations.get_mut(&key) {
                Some(slot) => {
                    if let Some(reply) = slot.take() {
                        operations.remove(&key);
                        if let Ok(mut queue) = queue.lock() {
                            queue.canceled.remove(&key);
                        }
                        reply
                    } else {
                        Reply::Admitted { key }
                    }
                }
                None => Reply::Error("unknown mount operation".into()),
            },
            Command::PollAdmission { key } if fd.is_none() => match operations.get(&key) {
                Some(None) => Reply::Command(None),
                Some(Some(reply)) => {
                    let result = match reply {
                        Reply::Done => Some(CommandResult::Done),
                        Reply::Error(message) => Some(CommandResult::Failed {
                            failure: crate::WorkerFailure::invalid(message.clone()),
                        }),
                        Reply::Failed(failure) => Some(CommandResult::Failed {
                            failure: failure.clone(),
                        }),
                        Reply::Deferred(reason) => {
                            Some(CommandResult::Deferred { reason: *reason })
                        }
                        _ => None,
                    };
                    if let Some(result) = result {
                        operations.remove(&key);
                        if let Ok(mut queue) = queue.lock() {
                            queue.canceled.remove(&key);
                        }
                        Reply::Command(Some(result))
                    } else {
                        Reply::Error("invalid mount admission result".into())
                    }
                }
                None => Reply::Error("unknown mount operation".into()),
            },
            Command::AcknowledgeSync { operation_id } if fd.is_none() => {
                match operations.get(&operation_id) {
                    Some(Some(_)) => {
                        operations.remove(&operation_id);
                        if let Ok(mut queue) = queue.lock() {
                            queue.canceled.remove(&operation_id);
                        }
                        Reply::Done
                    }
                    Some(None) => Reply::Error("mount sync operation still active".into()),
                    None => Reply::Done,
                }
            }
            Command::CancelSync { operation_id } if fd.is_none() => {
                cancel(&queue, &actor, &mut operations, operation_id)?
            }
            Command::Shutdown if fd.is_none() => {
                stop(&queue, &actor);
                return Ok(());
            }
            Command::StartSync {
                id,
                restore,
                operation,
                blocking,
                timeout_ms,
            } if fd.is_none() => {
                if let Err(error) = operation.ensure_valid() {
                    Reply::Error(error)
                } else if (blocking && timeout_ms == 0)
                    || timeout_ms > 300_000
                    || id.is_empty()
                    || id.len() > 128
                {
                    Reply::Error("invalid mount sync admission".into())
                } else {
                    let key = operation.operation_id.clone();
                    admit(
                        &queue,
                        &actor,
                        &mut operations,
                        Job {
                            command: Command::Sync { id, restore },
                            fd: None,
                            operation: Some(operation),
                            key: key.clone(),
                            timeout: (timeout_ms != 0).then(|| Duration::from_millis(timeout_ms)),
                            admitted: Instant::now(),
                            preemptible: !blocking,
                        },
                        capacity,
                        blocking,
                    )?
                }
            }
            mut command => {
                sequence = sequence
                    .checked_add(1)
                    .ok_or_else(|| io::Error::other("mount operation identity exhausted"))?;
                let key = format!("private-{sequence}");
                if let Command::Detach { id } = &command
                    && fd.is_none()
                    && crate::retirement::retire_idle(
                        id,
                        key.clone(),
                        &queue,
                        &actor,
                        &mut operations,
                    )?
                {
                    crate::retirement::filter_status(&mut status, &actor);
                    control::send(&socket, &Reply::Done, None)?;
                    continue;
                }
                let attach_blocking = match command {
                    Command::AdmitAttach {
                        id,
                        generation,
                        binding,
                        epoch,
                        direction,
                        blocking,
                    } => {
                        command = Command::Attach {
                            id,
                            generation,
                            binding,
                            epoch,
                            direction,
                        };
                        blocking
                    }
                    _ => false,
                };
                let timeout = if matches!(command, Command::Attach { .. }) {
                    Duration::from_secs(90)
                } else {
                    Duration::from_secs(60)
                };
                let blocking = attach_blocking
                    || matches!(
                        command,
                        Command::Sync { .. }
                            | Command::FreezeSync { .. }
                            | Command::Detach { .. }
                            | Command::DisconnectSource { .. }
                            | Command::Barrier { .. }
                    );
                admit(
                    &queue,
                    &actor,
                    &mut operations,
                    Job {
                        command,
                        fd,
                        operation: None,
                        key,
                        timeout: Some(timeout),
                        admitted: Instant::now(),
                        preemptible: !blocking,
                    },
                    capacity,
                    blocking,
                )?
            }
        };
        control::send(&socket, &reply, None)?;
    }
}

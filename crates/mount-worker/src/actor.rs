use crate::{
    actor_state::{ActiveWork, ActorControl, Completion, Queue},
    control::{Command, Reply},
    service::Service,
};
use firemage_mount_sync::OperationContext;
use std::{
    io,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
pub(crate) fn data_loop(
    service: &mut Service,
    queue: Arc<Mutex<Queue>>,
    actor: Arc<ActorControl>,
    completed: mpsc::Sender<Completion>,
) {
    let mut next_tick = Instant::now() + Duration::from_secs(1);
    loop {
        let job = match queue.lock() {
            Ok(mut queue) => {
                if queue.stopped {
                    return;
                }
                let job = queue.jobs.pop_front();
                queue.busy = job.is_some();
                job.map(|job| {
                    let context = OperationContext::new(
                        &service.definition.limits,
                        job.timeout.map(|timeout| job.admitted + timeout),
                    );
                    if let Ok(context) = &context
                        && let Ok(mut active) = actor.active.lock()
                    {
                        *active = Some(ActiveWork {
                            key: job.key.clone(),
                            context: context.clone(),
                            preemptible: job.preemptible,
                            started: Instant::now(),
                            attachment: crate::actor_state::attachment(&job.command),
                            source_epoch: match &job.command {
                                Command::Source { epoch, .. } => *epoch,
                                _ => service.source_epoch,
                            },
                        });
                    }
                    (job, context)
                })
            }
            Err(_) => return,
        };
        if let Some((job, context)) = job {
            if let Command::ServeEndpoint { binding, epoch } = &job.command {
                let endpoint = service.source.take();
                let stream = job.fd;
                if let (Some(endpoint), Some(stream)) = (endpoint, stream) {
                    let binding = binding.clone();
                    let epoch = *epoch;
                    let _ = completed.send(Completion {
                        key: job.key,
                        reply: Reply::Done,
                        status: service.status(),
                    });
                    let _ = firemage_mount_protocol::serve_with_timeout(
                        std::os::unix::net::UnixStream::from(stream),
                        service.definition.limits.clone(),
                        move |id, got_epoch| {
                            if id != binding || epoch != got_epoch {
                                return Err(io::Error::other("remote source binding mismatch"));
                            }
                            Ok(endpoint)
                        },
                        |_| Err(io::Error::other("source has no guest workload")),
                        firemage_mount_protocol::socket_timeout,
                    );
                    return;
                }
                let _ = completed.send(Completion {
                    key: job.key,
                    reply: Reply::Error("mount source endpoint unavailable".into()),
                    status: service.status(),
                });
                continue;
            }

            let reply = match context {
                Ok(context) => {
                    if queue
                        .lock()
                        .is_ok_and(|queue| queue.canceled.contains(&job.key) || queue.stopped)
                    {
                        context.cancel();
                    }
                    service.coordinator.set_operation_context(Some(context));
                    let attachment = crate::actor_state::attachment(&job.command);
                    let result = if let Some(operation) = job.operation {
                        service.sync_operation(&job.command, operation)
                    } else {
                        service.command(job.command, job.fd)
                    };
                    service.ensure_source_reusable();
                    actor
                        .source_epoch
                        .store(service.source_epoch, std::sync::atomic::Ordering::Release);
                    if let Ok(mut active) = actor.active.lock() {
                        *active = None;
                    }
                    service.coordinator.set_operation_context(None);
                    result.unwrap_or_else(|error| {
                        if firemage_mount_sync::work_interruption_kind(&error)
                            == Some(firemage_mount_sync::WorkInterruption::Yielded)
                        {
                            Reply::Yielded
                        } else {
                            let reconnect = attachment.as_ref().is_some_and(|id| {
                                service.attachments.get_mut(id).is_some_and(|attachment| {
                                    attachment.endpoint.inner_mut().is_reconnect_required()
                                })
                            });
                            Reply::Failed(crate::WorkerFailure::from_error(&error, reconnect))
                        }
                    })
                }
                Err(error) => Reply::Failed(crate::WorkerFailure::from_error(&error, false)),
            };
            let _ = completed.send(Completion {
                key: job.key,
                reply,
                status: service.status(),
            });
        } else if Instant::now() >= next_tick {
            if let Ok(context) = OperationContext::new(&service.definition.limits, None) {
                let pending = match queue.lock() {
                    Ok(pending) => pending,
                    Err(_) => return,
                };
                if pending.stopped {
                    return;
                }
                if !pending.jobs.is_empty() {
                    continue;
                }
                if let Ok(mut active) = actor.active.lock() {
                    *active = Some(ActiveWork {
                        key: "periodic".into(),
                        context: context.clone(),
                        preemptible: true,
                        started: Instant::now(),
                        attachment: service.periodic_attachment(),
                        source_epoch: service.source_epoch,
                    });
                }
                drop(pending);
                service.coordinator.set_operation_context(Some(context));
                service.tick();
                service.ensure_source_reusable();
                if let Ok(mut active) = actor.active.lock() {
                    *active = None;
                }
                let _ = completed.send(Completion {
                    key: "periodic".into(),
                    reply: Reply::Done,
                    status: service.status(),
                });
            }
            next_tick = Instant::now() + Duration::from_secs(1);
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

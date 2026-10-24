use crate::{deadline::DeadlineIo, frame::*, *};
use firemage_mount_sync::{Endpoint, ObservedWork};
use firemage_mount_types::Limits;
use std::io::{self, Read, Write};
#[derive(Clone, Copy)]
pub(crate) struct RequestContext<'a> {
    pub id: u64,
    pub epoch: u64,
    pub version: u32,
    pub limits: &'a Limits,
}

pub(crate) fn dispatch<T: Read + Write, B: FnMut(BarrierAction) -> io::Result<bool>>(
    stream: &mut DeadlineIo<T>,
    endpoint: &mut dyn Endpoint,
    request: Request,
    context: RequestContext<'_>,
    barrier: &mut B,
) -> io::Result<Response> {
    let RequestContext {
        id,
        epoch,
        version,
        limits,
    } = context;
    match request {
        Request::Hello { .. } => {
            stream.failed = true;
            Err(io::Error::other("duplicate mount handshake"))
        }
        Request::IsDirty => Ok(Response::Dirty {
            changed: endpoint.is_dirty()?,
        }),
        request @ (Request::Scan | Request::ScanCached) => {
            let cached = matches!(request, Request::ScanCached);
            let mut previous = ObservedWork::default();
            let mut frames = 0usize;
            let manifest = if version == LEGACY_VERSION {
                if cached {
                    endpoint.scan_cached()?
                } else {
                    endpoint.scan()?
                }
            } else if version >= DIAGNOSTIC_VERSION {
                endpoint.scan_with_activity(cached, &mut |work, mut activity| {
                    // Version 3 peers only understand the original scan counters.
                    activity.metrics = Default::default();
                    if work.entries < previous.entries
                        || work.bytes < previous.bytes
                        || work.entries > limits.max_entries as u64
                        || work.bytes > limits.max_total_bytes
                    {
                        return Err(io::Error::other("invalid mount work observation"));
                    }
                    if work != previous {
                        previous = work;
                        send(
                            stream,
                            id,
                            epoch,
                            &Response::Work {
                                entries: work.entries,
                                bytes: work.bytes,
                            },
                            limits.max_frame_bytes,
                        )?;
                    }
                    send(
                        stream,
                        id,
                        epoch,
                        &Response::Activity { activity },
                        limits.max_frame_bytes,
                    )
                })?
            } else {
                endpoint.scan_with_work(cached, &mut |work| {
                    frames += 1;
                    if work.entries < previous.entries
                        || work.bytes < previous.bytes
                        || work.entries > limits.max_entries as u64
                        || work.bytes > limits.max_total_bytes
                        || frames > 3 * (limits.max_entries.div_ceil(256) + 1)
                    {
                        return Err(io::Error::other("invalid mount work observation"));
                    }
                    previous = work;
                    send(
                        stream,
                        id,
                        epoch,
                        &Response::Work {
                            entries: work.entries,
                            bytes: work.bytes,
                        },
                        limits.max_frame_bytes,
                    )
                })?
            };
            if manifest.len().saturating_add(endpoint.skipped().len()) > limits.max_entries {
                return Err(io::Error::other("mount scan exceeds entry limit"));
            }
            firemage_mount_types::ensure_deferred_paths(
                endpoint.skipped(),
                endpoint.deferred_paths(),
                limits.max_entries,
            )
            .map_err(io::Error::other)?;
            if endpoint.retained_directories().len() > limits.max_entries
                || endpoint.retained_directories().iter().any(|path| {
                    !manifest.get(path).is_some_and(|entry| {
                        matches!(entry.kind, firemage_mount_types::EntryKind::Directory)
                    })
                })
            {
                return Err(io::Error::other("invalid retained directory proof"));
            }
            for (path, entry) in manifest {
                send(
                    stream,
                    id,
                    epoch,
                    &Response::Entry { path, entry },
                    limits.max_frame_bytes,
                )?;
            }
            for path in endpoint.skipped() {
                send(
                    stream,
                    id,
                    epoch,
                    &Response::Skipped { path: path.clone() },
                    limits.max_frame_bytes,
                )?;
            }
            if version >= PREVIOUS_VERSION {
                for path in endpoint.retained_directories() {
                    send(
                        stream,
                        id,
                        epoch,
                        &Response::RetainedDirectory { path: path.clone() },
                        limits.max_frame_bytes,
                    )?;
                }
            }
            if version >= DIAGNOSTIC_VERSION {
                for path in endpoint.deferred_paths() {
                    send(
                        stream,
                        id,
                        epoch,
                        &Response::Deferred { path: path.clone() },
                        limits.max_frame_bytes,
                    )?;
                }
                for issue in endpoint.scan_issues().iter().take(64) {
                    issue.ensure_valid().map_err(io::Error::other)?;
                    send(
                        stream,
                        id,
                        epoch,
                        &Response::ScanIssue {
                            issue: issue.clone(),
                        },
                        limits.max_frame_bytes,
                    )?;
                }
            }
            Ok(Response::Done)
        }
        Request::Read { path, expected } => {
            if let Some(context) = &stream.context {
                context.observe_entry("read", &path, &expected)?;
            }
            crate::server_transfer::read(stream, endpoint, path, expected, context)
        }
        Request::Apply {
            path,
            expected,
            desired,
        } => {
            if let Some(context) = &stream.context {
                context.observe_entry("apply", &path, &desired)?;
            }
            crate::server_transfer::apply(stream, endpoint, path, expected, desired, context)
        }
        Request::Remove { path, expected } => {
            endpoint.remove(&path, &expected)?;
            Ok(Response::Done)
        }
        Request::ApplyBatch { entries } if version == VERSION => {
            crate::server_batch::apply(stream, endpoint, entries, context)
        }
        Request::Barrier { action } => Ok(Response::Frozen {
            frozen: barrier(action)?,
        }),
        Request::BeginSync { operation } if version >= PREVIOUS_VERSION => {
            operation.ensure_valid().map_err(io::Error::other)?;
            Ok(Response::SyncTicket {
                ticket: endpoint.begin_sync(operation)?,
            })
        }
        Request::ReportCommitted { ticket, revision } if version >= PREVIOUS_VERSION => {
            ticket.ensure_valid().map_err(io::Error::other)?;
            endpoint.report_committed(&ticket, revision)?;
            Ok(Response::Done)
        }
        _ => {
            stream.failed = true;
            Err(io::Error::other("unsupported mount operation"))
        }
    }
}

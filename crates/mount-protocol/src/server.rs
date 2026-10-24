use crate::{deadline::DeadlineIo, frame::*, *};
use firemage_mount_sync::{Endpoint, OperationContext, endpoint_error_kind};
use firemage_mount_types::Limits;
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

/// The caller enters confinement before parsing; bind authorizes attachment and epoch.
pub fn serve<T, F, B>(stream: T, limits: Limits, bind: F, barrier: B) -> io::Result<()>
where
    T: Read + Write,
    F: FnOnce(&str, u64) -> io::Result<Box<dyn Endpoint>>,
    B: FnMut(BarrierAction) -> io::Result<bool>,
{
    let selected = limits.clone();
    serve_inner(
        stream,
        limits,
        |id, epoch| Ok((bind(id, epoch)?, selected)),
        barrier,
        None,
    )
}
pub fn serve_with_timeout<T, F, B>(
    stream: T,
    limits: Limits,
    bind: F,
    barrier: B,
    timeout: fn(&T, Option<Duration>) -> io::Result<()>,
) -> io::Result<()>
where
    T: Read + Write,
    F: FnOnce(&str, u64) -> io::Result<Box<dyn Endpoint>>,
    B: FnMut(BarrierAction) -> io::Result<bool>,
{
    let selected = limits.clone();
    serve_bound_with_timeout(
        stream,
        limits,
        |id, epoch| Ok((bind(id, epoch)?, selected)),
        barrier,
        timeout,
    )
}
/// Bind selects authorized attachment limits; the initial frame envelope never widens.
pub fn serve_bound_with_timeout<T, F, B>(
    stream: T,
    limits: Limits,
    bind: F,
    barrier: B,
    timeout: fn(&T, Option<Duration>) -> io::Result<()>,
) -> io::Result<()>
where
    T: Read + Write,
    F: FnOnce(&str, u64) -> io::Result<(Box<dyn Endpoint>, Limits)>,
    B: FnMut(BarrierAction) -> io::Result<bool>,
{
    serve_inner(stream, limits, bind, barrier, Some(timeout))
}
fn serve_inner<T, F, B>(
    stream: T,
    limits: Limits,
    bind: F,
    mut barrier: B,
    timeout: Option<crate::deadline::Timeout<T>>,
) -> io::Result<()>
where
    T: Read + Write,
    F: FnOnce(&str, u64) -> io::Result<(Box<dyn Endpoint>, Limits)>,
    B: FnMut(BarrierAction) -> io::Result<bool>,
{
    limits.ensure_valid().map_err(io::Error::other)?;
    let mut stream = DeadlineIo {
        inner: stream,
        setter: timeout,
        timeout: None,
        deadline: Some(Instant::now() + Duration::from_secs(30)),
        context: None,
        failed: false,
        interrupted: None,
    };
    let (mut endpoint, limits, version, epoch) =
        crate::server_handshake::bind(&mut stream, limits, bind)?;
    let mut last_id = 0u64;
    let mut pass = None;
    loop {
        stream.deadline = None;
        stream.context = None;
        endpoint.set_operation_context(None);
        let mut first = [0];
        stream.read_exact(&mut first)?;
        stream.deadline = Some(Instant::now() + Duration::from_secs(30));
        let (id, got_epoch, frame) =
            read_after_first(&mut stream, limits.max_frame_bytes, first[0])?;
        if got_epoch != epoch
            || id
                != last_id
                    .checked_add(1)
                    .ok_or_else(|| io::Error::other("mount request id exhausted"))?
        {
            return Err(io::Error::other("stale mount request"));
        }
        last_id = id;
        let Frame::Control(data) = frame else {
            return Err(io::Error::other("expected mount request"));
        };
        let request: Request = serde_json::from_slice(&data).map_err(io::Error::other)?;
        stream.ensure_budget()?;
        let is_begin = matches!(request, Request::BeginSync { .. });
        let is_report = matches!(request, Request::ReportCommitted { .. });
        let context = request_context(&request, &limits, pass.as_ref())?;
        context.resume()?;
        context.checkpoint()?;
        if is_begin {
            pass = Some(context.clone());
        }
        stream.deadline = None;
        stream.context = Some(context.clone());
        endpoint.set_operation_context(Some(context.clone()));
        let legacy_remove = version == LEGACY_VERSION && matches!(request, Request::Remove { .. });
        let result = crate::server_dispatch::dispatch(
            &mut stream,
            endpoint.as_mut(),
            request,
            crate::server_dispatch::RequestContext {
                id,
                epoch,
                version,
                limits: &limits,
            },
            &mut barrier,
        );
        match result {
            Ok(reply) => {
                #[cfg(feature = "benchmark-faults")]
                if matches!(
                    &reply,
                    Response::Applied { .. } | Response::BatchDone { .. }
                ) {
                    firemage_mount_sync::benchmark::checkpoint("lost-ack", None);
                }
                send(&mut stream, id, epoch, &reply, limits.max_frame_bytes)?;
                context.pause()?;
                if is_report {
                    pass = None;
                }
            }
            Err(error) => {
                if stream.failed {
                    return Err(error);
                }
                if firemage_mount_sync::work_interruption_kind(&error).is_some() {
                    // Framing is intact; allow one bounded terminal reply after budget expiry.
                    stream.context = None;
                    stream.deadline = Some(Instant::now() + Duration::from_secs(1));
                }
                send(
                    &mut stream,
                    id,
                    epoch,
                    &failure(&error, version),
                    limits.max_frame_bytes,
                )?;
                if !legacy_remove
                    && (version == LEGACY_VERSION || endpoint_error_kind(&error).is_none())
                {
                    return Err(error);
                }
                context.pause()?;
            }
        }
    }
}

// Status and lifecycle probes neither borrow nor renew a retained synchronization pass.
fn request_context(
    request: &Request,
    limits: &Limits,
    pass: Option<&OperationContext>,
) -> io::Result<OperationContext> {
    if matches!(
        request,
        Request::BeginSync { .. } | Request::IsDirty | Request::Barrier { .. }
    ) {
        OperationContext::active_server(limits)
    } else {
        pass.cloned()
            .map_or_else(|| OperationContext::active_server(limits), Ok)
    }
}

fn failure(error: &io::Error, version: u32) -> Response {
    let message = error
        .to_string()
        .chars()
        .take(512)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if version == LEGACY_VERSION {
        return Response::Error { message };
    }
    let code = if version >= DIAGNOSTIC_VERSION
        && firemage_mount_sync::work_interruption_kind(error)
            == Some(firemage_mount_sync::WorkInterruption::BudgetExhausted)
    {
        FailureCode::BudgetExhausted
    } else {
        match endpoint_error_kind(error) {
            Some(firemage_mount_sync::EndpointErrorKind::Changed) => FailureCode::Changed,
            Some(firemage_mount_sync::EndpointErrorKind::DirectoryNotEmpty) => {
                FailureCode::DirectoryNotEmpty
            }
            None => FailureCode::Failed,
        }
    };
    Response::Failure { code, message }
}

#[cfg(test)]
#[path = "tests/server_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/binding_tests.rs"]
mod binding_tests;

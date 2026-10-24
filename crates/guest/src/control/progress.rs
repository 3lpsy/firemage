use firemage_guest_control_protocol::{Command, Request, Response, Status};
use std::{
    io,
    sync::atomic::{AtomicUsize, Ordering},
};

pub(super) fn reply(
    request: &Request,
    view: &crate::mount_progress::ProgressView,
) -> io::Result<Response> {
    Ok(Response {
        version: request.version,
        request_id: request.request_id.clone(),
        status: Status::default(),
        error: None,
        usb: None,
        shutdown: None,
        mount_capabilities: matches!(request.command, Command::MountCapabilities)
            .then(firemage_guest_control_protocol::MountCapabilities::current),
        mount_progress: Some(view.status()?),
    })
}

pub(super) struct Slot<'a>(&'a AtomicUsize);
impl<'a> Slot<'a> {
    pub(super) fn acquire(count: &'a AtomicUsize, maximum: usize) -> io::Result<Self> {
        count
            .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current < maximum).then_some(current + 1)
            })
            .map_err(|_| io::Error::other("guest control is busy"))?;
        Ok(Self(count))
    }
}
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

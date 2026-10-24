use crate::{deadline::DeadlineIo, frame::*, *};
use firemage_mount_sync::{EndpointErrorKind, OperationContext, endpoint_error};
use firemage_mount_types::{Limits, RelativePath};
use std::io::{self, Read, Write};
use std::time::Duration;

pub struct RemoteEndpoint<T> {
    pub(crate) stream: DeadlineIo<T>,
    pub(crate) epoch: u64,
    pub(crate) id: u64,
    pub(crate) limits: Limits,
    pub(crate) identity: Option<String>,
    pub(crate) skipped: Vec<RelativePath>,
    pub(crate) deferred: Vec<RelativePath>,
    pub(crate) retained: Vec<RelativePath>,
    pub(crate) issues: Vec<firemage_mount_types::ScanIssue>,
    pub(crate) context: Option<OperationContext>,
    pub(crate) ordered_ignores: bool,
}

#[cfg(test)]
#[path = "tests/poison_tests.rs"]
mod tests;
impl<T: Read + Write + Send> RemoteEndpoint<T> {
    pub fn with_operation_timeout(
        mut self,
        timeout: fn(&T, Option<Duration>) -> io::Result<()>,
    ) -> Self {
        self.stream.setter = Some(timeout);
        self.stream.timeout = None;
        self
    }
    pub(crate) fn poison<U>(&mut self, error: io::Error) -> io::Result<U> {
        self.stream.failed = true;
        Err(error)
    }
    // Local rate adapters share this RPC's context; a canceled transfer also loses framing.
    pub(crate) fn poison_operation<U>(&mut self, error: io::Error) -> io::Result<U> {
        let interruption = self
            .stream
            .context
            .as_ref()
            .and_then(|context| context.checkpoint().err());
        if let Some(interruption) = interruption
            && (firemage_mount_sync::work_interruption_kind(&error)
                == Some(firemage_mount_sync::WorkInterruption::Canceled)
                || error.kind() == io::ErrorKind::TimedOut)
        {
            let error = self.stream.fail(interruption);
            return self.poison(error);
        }
        self.poison(error)
    }
    /// A locally interrupted transport requires a new authorized session, never stream reuse.
    pub fn is_reconnect_required(&self) -> bool {
        self.stream.interrupted.is_some()
    }
    pub(crate) fn request(&mut self, request: Request) -> io::Result<()> {
        if self.stream.failed {
            return Err(self.stream.poisoned());
        }
        self.stream.deadline = None;
        self.stream.context = Some(match &self.context {
            Some(context) => context.clone(),
            None => OperationContext::new(&self.limits, None)?,
        });
        self.id = self
            .id
            .checked_add(1)
            .ok_or_else(|| io::Error::other("mount request id exhausted"))?;
        if let Err(error) = send(
            &mut self.stream,
            self.id,
            self.epoch,
            &request,
            self.limits.max_frame_bytes,
        ) {
            return self.poison(error);
        }
        Ok(())
    }
    pub(crate) fn response(&mut self) -> io::Result<Response> {
        let response = match receive(
            &mut self.stream,
            self.id,
            self.epoch,
            self.limits.max_frame_bytes,
        ) {
            Ok(response) => response,
            Err(error) => return self.poison(error),
        };
        match response {
            Response::Failure { code, message } => {
                let message: String = message
                    .chars()
                    .take(512)
                    .map(|c| if c.is_control() { '?' } else { c })
                    .collect();
                match code {
                    FailureCode::Changed => {
                        Err(endpoint_error(EndpointErrorKind::Changed, message))
                    }
                    FailureCode::DirectoryNotEmpty => Err(endpoint_error(
                        EndpointErrorKind::DirectoryNotEmpty,
                        message,
                    )),
                    FailureCode::Failed => self.poison(io::Error::other(message)),
                    FailureCode::BudgetExhausted => {
                        let error = self.stream.fail(firemage_mount_sync::work_interruption(
                            firemage_mount_sync::WorkInterruption::BudgetExhausted,
                        ));
                        self.poison(error)
                    }
                }
            }
            Response::Error { .. } => {
                self.poison(io::Error::other("unexpected legacy mount failure"))
            }
            response => Ok(response),
        }
    }
    pub(crate) fn done(&mut self) -> io::Result<()> {
        match self.response()? {
            Response::Done => Ok(()),
            _ => self.poison(io::Error::other("unexpected mount response")),
        }
    }
    pub fn barrier(&mut self, action: BarrierAction) -> io::Result<bool> {
        self.request(Request::Barrier { action })?;
        match self.response()? {
            Response::Frozen { frozen } => Ok(frozen),
            _ => self.poison(io::Error::other("unexpected barrier response")),
        }
    }
    pub fn into_inner(self) -> T {
        self.stream.inner
    }
}

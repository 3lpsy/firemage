#[cfg(test)]
use crate::control::{Command, Reply};
use firemage_mount_protocol::{BarrierAction, RemoteEndpoint};
use firemage_mount_sync::{Coordinator, Endpoint, FilteredEndpoint};
use firemage_mount_types::{Direction, MountDefinition};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;

pub(crate) struct Attachment {
    pub(crate) endpoint: FilteredEndpoint<RemoteEndpoint<UnixStream>>,
    pub(crate) direction: Direction,
    pub(crate) frozen: bool,
    pub(crate) state: crate::AttachmentState,
    pub(crate) error: Option<String>,
    pub(crate) operation: Option<firemage_mount_types::SyncOperation>,
    pub(crate) diagnostic: firemage_mount_types::MountDiagnosticSnapshot,
}
impl Attachment {
    pub(crate) fn is_periodic(&self) -> bool {
        !self.frozen
            && matches!(
                self.state,
                crate::AttachmentState::Live | crate::AttachmentState::Retrying
            )
    }
}
pub(crate) struct Service {
    pub(crate) actor: Option<Arc<crate::actor_state::ActorControl>>,
    pub(crate) definition: MountDefinition,
    pub(crate) source: Option<Box<dyn Endpoint>>,
    pub(crate) attachments: BTreeMap<String, Attachment>,
    pub(crate) coordinator: Coordinator,
    pub(crate) error: Option<String>,
    pub(crate) source_epoch: u64,
    pub(crate) source_failed: Arc<AtomicBool>,
    pub(crate) source_audit: std::time::Instant,
    pub(crate) cursor: usize,
    pub(crate) source_pending: BTreeSet<String>,
}

impl Service {
    pub(crate) fn endpoint(
        &self,
        fd: Option<OwnedFd>,
        binding: String,
        epoch: u64,
    ) -> io::Result<RemoteEndpoint<UnixStream>> {
        let stream = UnixStream::from(fd.ok_or_else(|| io::Error::other("mount socket missing"))?);
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        stream.set_write_timeout(Some(Duration::from_secs(30)))?;
        RemoteEndpoint::connect_with_filters(
            stream,
            binding,
            epoch,
            self.definition.limits.clone(),
            |stream, timeout| {
                stream.set_read_timeout(timeout)?;
                stream.set_write_timeout(timeout)
            },
            self.coordinator.operation_context(),
            &self.definition.filter(),
        )
    }
    pub(crate) fn status(&self) -> crate::WorkerStatus {
        crate::WorkerStatus {
            active_attachment: None,
            activity: None,
            diagnostics: self
                .attachments
                .iter()
                .map(|(id, attachment)| {
                    (
                        id.clone(),
                        crate::diagnostics::bounded_snapshot(
                            attachment.diagnostic.clone(),
                            self.attachments.len(),
                        ),
                    )
                })
                .collect(),
            revision: self.coordinator.revision(),
            attachments: self.attachments.len(),
            source_connected: self.source.is_some(),
            source_failed: self
                .source_failed
                .load(std::sync::atomic::Ordering::Acquire),
            source_epoch: self.source_epoch,
            failed_attachments: self
                .attachments
                .iter()
                .filter(|(_, attachment)| attachment.state == crate::AttachmentState::Failed)
                .map(|(id, _)| id.clone())
                .collect(),
            attachment_states: self
                .attachments
                .iter()
                .map(|(id, attachment)| (id.clone(), attachment.state))
                .collect(),
            attachment_errors: self
                .attachments
                .iter()
                .filter_map(|(id, attachment)| {
                    attachment.error.clone().map(|error| (id.clone(), error))
                })
                .collect(),
            error: self
                .attachments
                .values()
                .find_map(|attachment| attachment.error.clone())
                .or_else(|| self.error.clone()),
        }
    }
    pub(crate) fn configure_context(&mut self) {
        let context = self.coordinator.operation_context();
        if let Some(source) = &mut self.source {
            source.set_operation_context(context.as_ref().map(|context| context.scoped("source")));
        }
        for attachment in self.attachments.values_mut() {
            attachment
                .endpoint
                .set_operation_context(context.as_ref().map(|context| context.scoped("guest")));
        }
    }
    pub(crate) fn sync(&mut self, id: &str, restore: bool) -> io::Result<u64> {
        self.sync_mode(id, restore, false)
    }
    pub(crate) fn barrier(&mut self, id: &str, action: BarrierAction) -> io::Result<bool> {
        let attachment = self
            .attachments
            .get_mut(id)
            .ok_or_else(|| io::Error::other("mount attachment missing"))?;
        let frozen = attachment.endpoint.inner_mut().barrier(action)?;
        attachment.frozen =
            matches!(action, BarrierAction::Freeze | BarrierAction::StatusFrozen) && frozen;
        if matches!(action, BarrierAction::Ready)
            && attachment.state == crate::AttachmentState::InitialActive
        {
            attachment.state = crate::AttachmentState::Live;
        }
        Ok(frozen)
    }
    /// Managed runs are suspended once by their owner; legacy guests still use per-stream barriers.
    pub(crate) fn freeze_sync(&mut self, id: &str) -> io::Result<u64> {
        if self
            .attachments
            .get(id)
            .is_some_and(|attachment| attachment.operation.is_some())
        {
            if !self.barrier(id, BarrierAction::StatusFrozen)? {
                return Err(io::Error::other("managed guest workload is not frozen"));
            }
            return self.managed_sync(id, false);
        }
        let result = match self.barrier(id, BarrierAction::Freeze) {
            Ok(true) => self.sync(id, false),
            Ok(false) => Err(io::Error::other("guest workload did not freeze")),
            Err(error) => Err(error),
        };
        if result.is_err() {
            let _ = self.barrier(id, BarrierAction::Thaw);
        }
        result
    }
    pub(crate) fn sync_mode(&mut self, id: &str, restore: bool, periodic: bool) -> io::Result<u64> {
        let attachment = self
            .attachments
            .get_mut(id)
            .ok_or_else(|| io::Error::other("mount attachment missing"))?;
        let Some(source) = self.source.as_mut() else {
            if attachment.state == crate::AttachmentState::Failed {
                return Err(io::Error::other(
                    attachment
                        .error
                        .clone()
                        .unwrap_or_else(|| "mount binding is unavailable".into()),
                ));
            }
            attachment.state = if attachment.endpoint.inner_mut().is_reconnect_required() {
                crate::AttachmentState::Disconnected
            } else {
                crate::AttachmentState::Retrying
            };
            attachment.error = Some("mount source disconnected".into());
            return Err(crate::source::unavailable(io::Error::new(
                io::ErrorKind::NotConnected,
                "mount source disconnected",
            )));
        };
        let direction = if restore && attachment.direction != Direction::VmToHost {
            Direction::HostToVm
        } else {
            attachment.direction
        };
        let activity_context = self.coordinator.operation_context();
        let result = if periodic {
            let mut cached = crate::source::PeriodicSource {
                endpoint: source.as_mut(),
            };
            self.coordinator
                .synchronize(id, &mut cached, &mut attachment.endpoint, direction)
        } else {
            self.coordinator
                .synchronize(id, source.as_mut(), &mut attachment.endpoint, direction)
        };
        if result.is_ok() {
            if attachment.error.is_some() && attachment.operation.is_none() {
                tracing::info!(vm = id, "mount attachment synchronized after failure");
            }
            attachment.state = crate::AttachmentState::Live;
            attachment.error = None;
        }
        if let Err(error) = &result {
            self.record_attachment_error(id, error);
        }
        let managed = self
            .attachments
            .get(id)
            .is_some_and(|attachment| attachment.operation.is_some());
        self.record_scan_diagnostics(id, result.is_ok() && !managed);
        if let Some(attachment) = self.attachments.get_mut(id) {
            attachment.diagnostic.activity =
                activity_context.and_then(|context| context.activity().ok());
        }
        result
    }
}

#[cfg(test)]
#[path = "tests/service_tests.rs"]
mod tests;

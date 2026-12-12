use crate::{
    control::{Command, Reply},
    service::Service,
};
use firemage_mount_sync::Endpoint;
use std::io;

impl Service {
    pub(crate) fn sync_operation(
        &mut self,
        command: &Command,
        operation: firemage_mount_types::SyncOperation,
    ) -> io::Result<Reply> {
        let context = self.coordinator.operation_context();
        if let Some(context) = &context {
            context.require_completion_ack(true);
        }
        let previous_error = if let Command::Sync { id, .. } = command {
            self.attachments
                .get(id)
                .and_then(|attachment| attachment.diagnostic.error.clone())
        } else {
            None
        };
        let result = self.sync_operation_inner(command, operation);
        if result.is_ok()
            && let Some(context) = &context
        {
            context.require_completion_ack(false);
            context.set_phase(firemage_mount_types::SyncPhase::Complete);
        }
        if let Command::Sync { id, .. } = command {
            if let Err(error) = &result {
                self.record_attachment_error(id, error);
            }
            if result.is_ok() && previous_error.is_some() {
                tracing::info!(vm = id, "mount attachment synchronized after failure");
            }
            self.record_scan_diagnostics(id, result.is_ok());
            if let Some(attachment) = self.attachments.get_mut(id) {
                attachment.diagnostic.activity =
                    context.and_then(|context| context.activity().ok());
            }
        }
        result
    }
    fn sync_operation_inner(
        &mut self,
        command: &Command,
        operation: firemage_mount_types::SyncOperation,
    ) -> io::Result<Reply> {
        self.configure_context();
        let context = self.coordinator.operation_context();
        let Command::Sync { id, restore } = command else {
            return Err(io::Error::other("invalid mount sync operation"));
        };
        if self.coordinator.generations_for(id) != operation.binding_generation {
            return Err(io::Error::other("stale mount binding generation"));
        }
        let attachment = self
            .attachments
            .get_mut(id)
            .ok_or_else(|| io::Error::other("mount attachment missing"))?;
        let ticket = attachment.endpoint.begin_sync(operation.clone())?;
        attachment.operation = Some(operation);
        let revision = self.sync(id, *restore)?;
        // Partial progress is durable, but cannot release boot or acknowledge a final flush.
        if self.coordinator.is_deferred() {
            return Err(firemage_mount_sync::changed(
                "selected mount paths remain deferred; synchronization will retry",
            ));
        }
        let endpoint = &mut self
            .attachments
            .get_mut(id)
            .ok_or_else(|| io::Error::other("mount attachment missing"))?
            .endpoint;
        endpoint.set_operation_context(context.map(|context| context.scoped("guest")));
        endpoint.report_committed(&ticket, revision)?;
        endpoint.set_operation_context(None);
        Ok(Reply::Revision(revision))
    }
    pub(crate) fn managed_sync(&mut self, id: &str, restore: bool) -> io::Result<u64> {
        let operation = self
            .attachments
            .get(id)
            .and_then(|attachment| attachment.operation.clone());
        if let Some(mut operation) = operation {
            operation.operation_id = uuid::Uuid::new_v4().to_string();
            match self.sync_operation(
                &Command::Sync {
                    id: id.into(),
                    restore,
                },
                operation,
            )? {
                Reply::Revision(revision) => Ok(revision),
                _ => Err(io::Error::other("invalid managed sync result")),
            }
        } else {
            self.sync(id, restore)
        }
    }
}

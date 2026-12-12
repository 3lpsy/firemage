use crate::service::Service;
use firemage_mount_sync::Endpoint;
use std::time::Duration;
impl Service {
    fn is_retired(&self, id: &str) -> bool {
        self.actor.as_ref().is_some_and(|actor| {
            actor
                .retired
                .lock()
                .map_or(true, |retired| retired.contains(id))
        })
    }
    pub(crate) fn periodic_attachment(&self) -> Option<String> {
        let ids: Vec<_> = self
            .attachments
            .iter()
            .filter(|(id, attachment)| attachment.is_periodic() && !self.is_retired(id))
            .map(|(id, _)| id.clone())
            .collect();
        (!ids.is_empty()).then(|| ids[self.cursor % ids.len()].clone())
    }
    pub(crate) fn tick(&mut self) {
        let ids: Vec<_> = self
            .attachments
            .iter()
            .filter(|(id, attachment)| attachment.is_periodic() && !self.is_retired(id))
            .map(|(id, _)| id.clone())
            .collect();
        if ids.is_empty() {
            return;
        }
        let id = self
            .actor
            .as_ref()
            .and_then(|actor| actor.active.lock().ok()?.as_ref()?.attachment.clone())
            .filter(|id| ids.contains(id))
            .unwrap_or_else(|| ids[self.cursor % ids.len()].clone());
        self.cursor = self.cursor.wrapping_add(1);
        if let Some(actor) = &self.actor
            && let Ok(mut active) = actor.active.lock()
            && let Some(active) = &mut *active
        {
            active.attachment = Some(id.clone());
        }
        self.configure_context();
        let source_dirty = if matches!(
            self.definition.source,
            firemage_mount_types::MountSource::S3 { .. }
        ) {
            if self.source_audit.elapsed() >= Duration::from_secs(30) {
                self.source_audit = std::time::Instant::now();
                true
            } else {
                false
            }
        } else {
            match self
                .source
                .as_mut()
                .map(|source| source.is_dirty())
                .transpose()
            {
                Ok(value) => value.unwrap_or(false),
                Err(error) => {
                    self.record_attachment_error(&id, &error);
                    self.record_scan_diagnostics(&id, false);
                    self.set_error(Some(error.to_string()));
                    return;
                }
            }
        };
        if source_dirty {
            self.source_pending.extend(ids.iter().cloned());
        }
        let Some(attachment) = self.attachments.get_mut(&id) else {
            return;
        };
        let dirty = match attachment.endpoint.is_dirty() {
            Ok(value) => value,
            Err(error) => {
                self.record_attachment_error(&id, &error);
                self.record_scan_diagnostics(&id, false);
                self.set_error(Some(error.to_string()));
                return;
            }
        };
        if self.source_pending.remove(&id)
            || dirty
            || self.attachments[&id].state == crate::AttachmentState::Retrying
        {
            let operation = self.attachments[&id]
                .operation
                .clone()
                .map(|mut operation| {
                    operation.operation_id = uuid::Uuid::new_v4().to_string();
                    operation
                });
            let result = if let Some(operation) = operation {
                self.sync_operation(
                    &crate::control::Command::Sync {
                        id: id.clone(),
                        restore: false,
                    },
                    operation,
                )
                .map(|_| 0)
            } else {
                self.sync_mode(&id, false, true)
            };
            match result {
                Ok(_) => self.set_error(None),
                Err(error)
                    if firemage_mount_sync::work_interruption_kind(&error)
                        == Some(firemage_mount_sync::WorkInterruption::Yielded) =>
                {
                    self.set_error(None);
                }
                Err(error) => self.set_error(Some(error.to_string())),
            }
        } else {
            self.set_error(None);
        }
    }
}

use crate::{AttachmentState, service::Service};
use firemage_mount_sync::Endpoint;
use std::io;

impl Service {
    /// Closing a failed source ends its session, so the owner reconnects a fresh one.
    pub(crate) fn ensure_source_reusable(&mut self) {
        if self
            .source
            .as_ref()
            .is_some_and(|source| source.is_poisoned())
        {
            tracing::warn!(
                epoch = self.source_epoch,
                "mount source stream failed; waiting for a new session"
            );
            self.source = None;
        }
    }
    pub(crate) fn record_attachment_error(&mut self, id: &str, error: &io::Error) {
        let Some(attachment) = self.attachments.get_mut(id) else {
            return;
        };
        let reconnect = attachment.endpoint.inner_mut().is_reconnect_required();
        let failure = crate::WorkerFailure::from_error(error, reconnect);
        attachment.state = if reconnect {
            AttachmentState::Disconnected
        } else {
            match failure.kind {
                crate::FailureKind::Retryable
                | crate::FailureKind::Interrupted
                | crate::FailureKind::SourceUnavailable => AttachmentState::Retrying,
                crate::FailureKind::RestartRequired | crate::FailureKind::ActionRequired => {
                    AttachmentState::Failed
                }
            }
        };
        let yielded = attachment.state == AttachmentState::Retrying
            && firemage_mount_sync::work_interruption_kind(error)
                == Some(firemage_mount_sync::WorkInterruption::Yielded);
        let previous = attachment.error.clone();
        attachment.error = (!yielded).then(|| crate::diagnostics::bounded(&error.to_string(), 512));
        if let Some(error) = &attachment.error
            && previous.as_ref() != Some(error)
        {
            tracing::warn!(vm=id, error=%error, state=?attachment.state, "mount attachment synchronization failed");
        }
    }
}

use crate::Runtime;
use firemage_mount_types::MountDiagnosticSnapshot;

impl Runtime {
    /// Admission failures can happen before the worker has an attachment status to publish.
    pub(crate) async fn record_mount_failure(
        &self,
        mount: &str,
        vm: &str,
        failure: &firemage_mount_worker::WorkerFailure,
    ) -> anyhow::Result<()> {
        firemage_wire::ensure_asset_id(mount)?;
        firemage_wire::ensure_asset_id(vm)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .min(u64::MAX as u128) as u64;
        let error: String = failure
            .message
            .chars()
            .filter(|c| !c.is_control())
            .take(512)
            .collect();
        let snapshot = MountDiagnosticSnapshot {
            observed_at_ms: now,
            error: Some(error),
            ..Default::default()
        };
        let status = firemage_mount_worker::WorkerStatus {
            active_attachment: None,
            activity: None,
            diagnostics: [(vm.into(), snapshot)].into_iter().collect(),
            revision: 0,
            attachments: 0,
            source_connected: false,
            source_failed: false,
            source_epoch: 0,
            failed_attachments: vec![],
            attachment_states: Default::default(),
            attachment_errors: Default::default(),
            error: None,
        };
        self.record_mount_diagnostics(mount, &status).await
    }
}

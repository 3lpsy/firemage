use super::reasons::CaptureStopReason;
use crate::Netmon;

/// Every path that ends a VM's capture or removes its network.
impl Netmon<'_> {
    pub async fn shutdown_captures(&self) -> anyhow::Result<()> {
        let ids = self.capture_registry()?.keys().cloned().collect::<Vec<_>>();
        for id in ids {
            self.stop_capture_for(&id, CaptureStopReason::VmStopped)
                .await?;
        }
        Ok(())
    }

    /// Stops the capture of a VM: flush open flows, drain the writer, write the `stop` marker
    /// (Persistent) and read the final counters. Idempotent; no capture is a no-op.
    pub async fn stop_capture(&self, id: &str) {
        if let Err(error) = self
            .stop_capture_for(id, CaptureStopReason::VmStopped)
            .await
        {
            tracing::warn!(vm = id, "network capture stop failed: {error}");
        }
    }

    pub(super) async fn stop_capture_for(
        &self,
        id: &str,
        reason: CaptureStopReason,
    ) -> anyhow::Result<()> {
        let (host, captures, id) = (self.host.owned(), self.captures.clone(), id.to_owned());
        // Draining and its history lock must survive cancellation of the caller.
        firemage_runtime_host::spawn_operation(async move {
            Netmon::new(&*host, &captures)
                .stop_capture_owned(&id, reason)
                .await
        })
        .await?
    }

    async fn stop_capture_owned(&self, id: &str, reason: CaptureStopReason) -> anyhow::Result<()> {
        let _history = self.lock_network_history().await;
        let capture = self.try_capture(id)?;
        let Some(capture) = capture else {
            return Ok(());
        };
        capture.admission_closed.cancel();
        *capture
            .stop_reason
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = reason;
        if let Some(session) = &capture.session {
            let session = session.clone();
            let _ = firemage_runtime_host::spawn_blocking_operation(move || session.stop()).await;
        }
        capture.stop.cancel();
        let result = async {
            let writer = capture
                .writer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            if let Some(writer) = writer {
                writer.await?;
            }
            self.persist_capture_totals(&capture).await
        }
        .await;
        if result.is_ok() {
            self.capture_registry()?.remove(id);
            tracing::info!(
                vm = id,
                log_source = "network",
                ?reason,
                "network capture stopped"
            );
        }
        result
    }

    /// Capture stop followed by TAP and table removal; every stop path funnels through here.
    /// Logs its own failure: most callers continue a cleanup past it.
    pub async fn teardown_network(&self, id: &str) -> anyhow::Result<()> {
        self.stop_capture(id).await;
        if let Some(row) = firemage_queries::vms(self.host.db(), None)
            .await?
            .into_iter()
            .find(|row| row.id == id)
        {
            let spec: firemage_wire::VmSpec = serde_json::from_str(&row.spec)?;
            if spec.network.is_none()
                || spec.socket.is_some()
                || spec.security.mode == firemage_wire::IsolationMode::External
            {
                return Ok(());
            }
            self.host.ensure_stopped_process(&row).await?;
            if row.state == "defined"
                && row.pid.is_none()
                && !self.host.directory(id).exists()
                && !std::path::Path::new("/sys/class/net")
                    .join(firemage_network::identifiers(id)?.0)
                    .exists()
            {
                return Ok(());
            }
        } else if !self.host.directory(id).exists()
            && !std::path::Path::new("/sys/class/net")
                .join(firemage_network::identifiers(id)?.0)
                .exists()
        {
            // No retained installation or link evidence exists for a VM that never ran here.
            return Ok(());
        }
        let removed = firemage_network::remove(&self.host.network_routing()?, id).await;
        match &removed {
            Ok(()) => tracing::info!(vm = id, log_source = "network", "network removed"),
            Err(error) => {
                tracing::warn!(vm = id, log_source = "network", error = %format_args!("{error:#}"), "network cleanup failed")
            }
        }
        removed
    }
}

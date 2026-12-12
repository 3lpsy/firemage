use firemage_runtime_host::{OperationPermit, UpdateFreeze};
use std::future::Future;

impl crate::Runtime {
    pub(crate) fn spawn_operation<F>(
        &self,
        future: F,
    ) -> anyhow::Result<tokio::task::JoinHandle<F::Output>>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        firemage_runtime_host::spawn_admitted(self, future)
    }

    pub fn admit_operation(&self) -> anyhow::Result<OperationPermit> {
        self.operations.enter()
    }
    pub async fn freeze_for_update(&self) -> anyhow::Result<UpdateFreeze> {
        self.operations.freeze().await
    }
    pub async fn update_vm_blockers(&self) -> anyhow::Result<Vec<String>> {
        let mut blocked = 0usize;
        for row in firemage_queries::vms(&self.db, None).await? {
            if !matches!(row.state.as_str(), "defined" | "stopped" | "failed")
                || self.ensure_stopped_process(&row).await.is_err()
            {
                blocked += 1;
            }
        }
        Ok(if blocked == 0 {
            Vec::new()
        } else {
            vec![format!(
                "Stop all VMs before updating ({blocked} active or unconfirmed)."
            )]
        })
    }
}

#[cfg(test)]
mod tests;

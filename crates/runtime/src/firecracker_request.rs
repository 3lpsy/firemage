use crate::Runtime;
use firemage_wire::{RawRequest, RawResponse};

impl Runtime {
    /// Forwards one Firecracker API call under the VM lock; mutations refresh the record.
    pub async fn firecracker_request(
        &self,
        owner: &str,
        id: &str,
        input: RawRequest,
    ) -> anyhow::Result<RawResponse> {
        let _guard = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        if input.method != "GET" {
            self.ensure_maintenance_available(id, None)?;
            self.ensure_no_pending_restore(id)?;
            self.ensure_shutdown_not_pending(&row)?;
        }
        self.ensure_raw_request(&row, &input).await?;
        let (status, body) =
            firemage_firecracker::Firecracker::new(std::path::Path::new(&row.socket))?
                .request(&input.method, &input.path, input.body.as_ref())
                .await?;
        if input.method != "GET" {
            self.refresh(row).await?;
        }
        Ok(RawResponse { status, body })
    }
}

#[cfg(test)]
mod tests;

use crate::Core;
use firemage_orm::vms;
use tokio_util::sync::CancellationToken;

/// VM process and lifecycle facts only the runtime knows.
#[async_trait::async_trait]
pub trait Vms: Core {
    /// Fails while the VM's process may still use its disks.
    async fn ensure_stopped_process(&self, row: &vms::Model) -> anyhow::Result<()>;
    /// Fails once a Stop or access revocation has cancelled the VM's live update.
    fn ensure_live_update_active(&self, id: &str) -> anyhow::Result<()>;
    /// Cancelled with the VM's live update; a VM without one gets a token nothing cancels.
    fn live_update_token(&self, id: &str) -> CancellationToken;
    /// Fails while the VM has an incomplete live update, its own or a catalog update's.
    fn ensure_no_pending_update(&self, id: &str) -> anyhow::Result<()>;
}

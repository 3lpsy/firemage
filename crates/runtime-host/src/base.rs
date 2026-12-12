use crate::{Locks, OperationPermit};
use sea_orm::DatabaseConnection;
use std::path::PathBuf;
use tokio::sync::OwnedMutexGuard;

/// What every subsystem reads from the runtime: the store, config, locks, admission and paths.
#[async_trait::async_trait]
pub trait Core: Send + Sync {
    fn db(&self) -> &DatabaseConnection;
    fn config(&self) -> &firemage_config::Server;
    fn locks(&self) -> &Locks;
    /// Admission of the server's update freeze; detached work holds it until it finishes.
    fn admit_operation(&self) -> anyhow::Result<OperationPermit>;

    async fn lock(&self, id: &str) -> OwnedMutexGuard<()> {
        self.locks().lock(id).await
    }
    async fn try_lock(&self, id: &str) -> Option<OwnedMutexGuard<()>> {
        self.locks().try_lock(id).await
    }
    fn directory(&self, id: &str) -> PathBuf {
        self.config().data_dir().join("vms").join(id)
    }
    fn run_directory(&self, vm_id: &str, run_id: &str) -> PathBuf {
        self.directory(vm_id).join("runs").join(run_id)
    }
}

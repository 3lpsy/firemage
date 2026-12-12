use crate::backend::Backend;
use firemage_wire::{Snapshot, SnapshotRestore, SnapshotSave, Vm};

impl Backend {
    pub async fn save_snapshot(&self, id: &str, alias: String) -> anyhow::Result<Snapshot> {
        let client = self.remote_only("vm snapshot save")?;
        client
            .post(&format!("/v1/vms/{id}/snapshots"), &SnapshotSave { alias })
            .await
    }
    pub async fn restore_snapshot(&self, id: &str, snapshot_id: String) -> anyhow::Result<Vm> {
        let client = self.remote_only("vm snapshot restore")?;
        client
            .post(
                &format!("/v1/vms/{id}/snapshots/restore"),
                &SnapshotRestore { snapshot_id },
            )
            .await
    }
}

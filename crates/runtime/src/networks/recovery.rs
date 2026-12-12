use crate::{Runtime, edit::CatalogUpdate};
use firemage_wire::{NetworkSpec, VmSpec};

impl Runtime {
    /// The caller holds the catalog and affected VM locks; pending egress repair retains its closed gate.
    pub(crate) async fn recover_network_update(
        &self,
        update: &CatalogUpdate,
    ) -> anyhow::Result<()> {
        let _network = self.lock("networks").await;
        let network = firemage_queries::network(&self.db, &update.owner, &update.resource).await?;
        let spec: NetworkSpec = serde_json::from_str(&network.spec)?;
        let revision = super::live::revision(&spec)?;
        anyhow::ensure!(
            revision == update.before || revision == update.after,
            "network changed outside its incomplete update"
        );
        let mut rows = Vec::new();
        for saved in &update.vms {
            let row = match firemage_queries::vm(&self.db, &update.owner, &saved.id).await {
                Ok(row) => row,
                Err(error) if error.is::<firemage_queries::NotFound>() => continue,
                Err(error) => return Err(error),
            };
            if row.pid != saved.pid
                || row.process_start != saved.start
                || !matches!(row.state.as_str(), "running" | "paused" | "ready")
                || !row
                    .pid
                    .zip(row.process_start.as_deref())
                    .is_some_and(|(pid, start)| firemage_runtime_process::is_alive(pid, start))
            {
                continue;
            }
            let vm: VmSpec = serde_json::from_str(&row.spec)?;
            anyhow::ensure!(
                vm.network
                    .is_some_and(|attachment| attachment.network == update.resource),
                "VM network changed outside its incomplete update"
            );
            rows.push(row);
        }
        let result = async {
            for row in &rows {
                firemage_network::quiesce(&self.network_routing()?, &row.id).await?;
            }
            self.apply_network_rules(&rows, &spec).await
        }
        .await;
        if result.is_err() {
            self.fence_failed_network_update(&rows).await;
        }
        result
    }
}

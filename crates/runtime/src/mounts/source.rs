use super::manager::call_client;
use crate::Runtime;
use firemage_mount_types::{MountDefinition, MountSource};
use std::os::unix::net::UnixStream;

impl Runtime {
    /// `identity` names the client's directory; a different one than last time needs `rebind`.
    #[allow(clippy::too_many_arguments)]
    pub async fn connect_mount_source(
        &self,
        owner: &str,
        id: &str,
        stream: UnixStream,
        epoch: u64,
        identity: Option<String>,
        rebind: bool,
        revision: i64,
    ) -> anyhow::Result<()> {
        let _configuration = self.lock(&format!("mount-config:{id}")).await;
        let row = firemage_queries::mount_owned(&self.db, owner, id).await?;
        firemage_errors::ensure_state!(
            row.revision == revision && revision > 0,
            "mount definition changed; reload it and reconnect source"
        );
        let definition: MountDefinition = serde_json::from_str(&row.spec)?;
        let MountSource::Remote { endpoint_id } = definition.source else {
            return Err(firemage_errors::invalid!(
                "mount source is not a remote directory"
            ));
        };
        anyhow::ensure!(epoch > 0, "invalid source lease epoch");
        let worker = self.ensure_mount_worker_locked(owner, id, true).await?;
        call_client(worker, move |client| {
            client.set_source(stream, endpoint_id, epoch, identity, rebind)
        })
        .await
    }

    pub async fn disconnect_mount_source(
        &self,
        owner: &str,
        id: &str,
        epoch: u64,
    ) -> anyhow::Result<()> {
        firemage_queries::mount_owned(&self.db, owner, id).await?;
        let worker = self.mount_worker(id).await?;
        call_client(worker, move |client| client.disconnect_source(epoch)).await?;
        self.reap_idle_mount_worker(id).await
    }
}

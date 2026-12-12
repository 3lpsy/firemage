use super::state::{Credentials, Worker};
use firemage_egress_proxy::{BrokerConnection, BrokerHandler};
use std::{future::Future, pin::Pin};
use tokio::io::AsyncReadExt;
pub(super) struct Relay {
    pub vm: String,
    pub owner: String,
    pub run: Option<String>,
    pub revision: u64,
    pub process_start: String,
    pub db: firemage_queries::DatabaseConnection,
    pub authority: firemage_runtime_hardware::OwnerAuthority,
    pub state: Credentials,
    pub cancel: tokio_util::sync::CancellationToken,
}
impl BrokerHandler for Relay {
    fn serve(&self, mut connection: BrokerConnection) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let valid = self.vm == connection.vm
            && self.run == connection.run
            && self.revision == connection.generation;
        let (db, state, owner, vm, start, cancel) = (
            self.db.clone(),
            self.state.clone(),
            self.owner.clone(),
            self.vm.clone(),
            self.process_start.clone(),
            self.cancel.clone(),
        );
        let authority = self.authority.clone();
        Box::pin(async move {
            if !valid || cancel.is_cancelled() {
                return;
            }
            let served = async {
                let mut binding = [0u8; 16];
                tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    connection.stream.read_exact(&mut binding),
                )
                .await??;
                let binding = uuid::Uuid::from_bytes(binding).to_string();
                authority.ensure(&owner).await?;
                let row = firemage_queries::vm(&db, &owner, &vm).await?;
                anyhow::ensure!(
                    row.state == "running"
                        && row.process_start.as_deref() == Some(&start)
                        && row
                            .pid
                            .is_some_and(|pid| firemage_runtime_process::is_alive(pid, &start)),
                    "VM credential lease is no longer current"
                );
                let worker = {
                    let active = state.active.lock().await;
                    let active = active
                        .values()
                        .find(|active| {
                            active.owner == owner
                                && active.vm == vm
                                && active.process_start == start
                                && active.bindings.contains(&binding)
                        })
                        .ok_or_else(|| anyhow::anyhow!("credential binding is unavailable"))?;
                    state.ensure_active_unlock(active).await?;
                    let Worker::Ssh(worker) = &active.worker else {
                        anyhow::bail!("credential is not an SSH agent");
                    };
                    worker.clone()
                };
                let mut upstream = worker.connect(&binding).await?;
                tokio::io::copy_bidirectional(&mut connection.stream, &mut upstream).await?;
                anyhow::Ok(())
            };
            tokio::select! {
                result = served => {
                    if let Err(error) = result {
                        tracing::debug!(vm, log_source = "credentials", error = %format_args!("{error:#}"), "credential relay connection refused");
                    }
                }
                _ = cancel.cancelled() => {}
                _ = connection.cancel.cancelled() => {}
            }
        })
    }
}

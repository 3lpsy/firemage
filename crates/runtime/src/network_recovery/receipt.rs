use crate::Runtime;
use firemage_wire::VmSpec;
use std::os::unix::fs::MetadataExt;
use std::time::{Duration, Instant};

pub(crate) struct NetworkReceipt {
    identity: NetworkReceiptIdentity,
    pub(super) expires: Instant,
}
impl NetworkReceipt {
    pub(super) fn admitted(identity: NetworkReceiptIdentity) -> Self {
        Self {
            identity,
            expires: Instant::now() + Duration::from_secs(15),
        }
    }
}

#[derive(PartialEq, Eq)]
pub(crate) struct NetworkReceiptIdentity {
    owner: String,
    spec: String,
    state: String,
    network: String,
    egress: String,
    pid: i32,
    start: String,
    socket: (u64, u64),
    routing: firemage_network::RoutingContext,
}

impl Runtime {
    // A receipt only saves repeated read-only observation; mutation APIs always gather fresh proof.
    pub(crate) async fn is_network_receipt_current(
        &self,
        row: &firemage_orm::vms::Model,
    ) -> anyhow::Result<bool> {
        let current = self.network_receipt(row).await?;
        let mut receipts = self.network_receipts.lock().await;
        if current.as_ref().is_some_and(|identity| {
            receipts.get(&row.id).is_some_and(|receipt| {
                receipt.expires > Instant::now() && receipt.identity == *identity
            })
        }) {
            return Ok(true);
        }
        receipts.remove(&row.id);
        Ok(false)
    }

    pub(crate) async fn forget_network_receipt(&self, id: &str) {
        self.network_receipts.lock().await.remove(id);
    }

    pub(crate) async fn network_receipt(
        &self,
        row: &firemage_orm::vms::Model,
    ) -> anyhow::Result<Option<NetworkReceiptIdentity>> {
        if row.error.is_some() || self.is_egress_recovery_pending(row) {
            return Ok(None);
        }
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if spec.socket.is_some() || spec.security.mode == firemage_wire::IsolationMode::External {
            return Ok(None);
        }
        let Some(attachment) = &spec.network else {
            return Ok(None);
        };
        let Some((pid, start)) = row.pid.zip(row.process_start.as_deref()) else {
            return Ok(None);
        };
        if !firemage_runtime_process::is_alive(pid, start) {
            return Ok(None);
        }
        let Ok(socket) = std::fs::metadata(&row.socket) else {
            return Ok(None);
        };
        let network =
            firemage_queries::network(&self.db, &row.owner_id, &attachment.network).await?;
        let effective = self.network_recovery_spec(row, &spec).await?;
        let egress =
            serde_json::to_string(&self.effective_egress(&row.owner_id, &effective).await?)?;
        Ok(Some(NetworkReceiptIdentity {
            owner: row.owner_id.clone(),
            spec: row.spec.clone(),
            state: row.state.clone(),
            network: network.spec,
            egress,
            pid,
            start: start.into(),
            socket: (socket.dev(), socket.ino()),
            routing: self.network_routing()?,
        }))
    }
}

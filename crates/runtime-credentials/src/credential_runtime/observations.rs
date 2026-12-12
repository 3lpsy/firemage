use std::sync::{Arc, LazyLock};
static PENDING: LazyLock<Arc<tokio::sync::Semaphore>> =
    LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(128)));

pub(super) fn queue(
    db: firemage_queries::DatabaseConnection,
    owner: String,
    event: firemage_wire::IdentityEvent,
) {
    tracing::info!(vm=event.vm_id.as_deref(),identity=event.identity_id.as_deref(),action=%event.action,reason=%event.reason,outcome=%event.outcome,duration_ms=event.duration_ms,message=%event.message,"credential activity");
    let Ok(permit) = PENDING.clone().try_acquire_owned() else {
        tracing::warn!("credential activity retention queue is full");
        return;
    };
    tokio::spawn(async move {
        let _permit = permit;
        if let Err(error) = firemage_queries::record_identity_event(&db, &owner, &event).await {
            tracing::warn!(%error,"credential activity could not be retained");
        }
    });
}

impl crate::CredentialRuntime {
    /// Called after credential and egress producers stop, before the update backup.
    pub async fn drain_credential_observations(&self) -> anyhow::Result<()> {
        let _drained = PENDING.clone().acquire_many_owned(128).await?;
        Ok(())
    }
}

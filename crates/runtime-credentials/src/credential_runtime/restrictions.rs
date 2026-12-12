use super::state::UnlockLease;
use crate::CredentialRuntime;
use firemage_queries::credential_deadline_now_ns;
use std::time::{Duration, Instant};

// Sample the durable clock first so conversion can shorten, but never extend, the deadline.
pub(super) fn persistent_deadline(deadline: Option<Instant>) -> anyhow::Result<Option<i64>> {
    deadline
        .map(|deadline| {
            let now = credential_deadline_now_ns()?;
            let remaining = i64::try_from(
                deadline
                    .saturating_duration_since(Instant::now())
                    .as_nanos(),
            )?;
            now.checked_add(remaining)
                .ok_or_else(|| anyhow::anyhow!("credential deadline overflow"))
        })
        .transpose()
}

impl CredentialRuntime {
    // The caller holds managed-identities; teardown clears memory but preserves this run's restrictions.
    pub(super) async fn restore_credential_restriction(
        &self,
        vm: &firemage_orm::vms::Model,
        identity: &str,
    ) -> anyhow::Result<()> {
        let _state = self.lock(&format!("credential-state:{}", vm.id)).await;
        let key = (vm.id.clone(), identity.to_owned());
        if self.credential_runtime.locked.lock().await.contains(&key)
            || self
                .credential_runtime
                .leases
                .lock()
                .await
                .contains_key(&key)
        {
            return Ok(());
        }
        let Some(row) =
            firemage_queries::credential_restriction(self.db(), &vm.owner_id, &vm.id, identity)
                .await?
        else {
            return Ok(());
        };
        if row.process_start != vm.process_start.as_deref().unwrap_or_default() {
            return Ok(());
        }
        let token = row
            .unlock_token
            .ok_or(super::admission::UnlockFailure::Locked)?;
        firemage_wire::ensure_identity_id(&token)?;
        let expires_at = row
            .expires_at_ns
            .map(|deadline| {
                let instant = Instant::now();
                let remaining = deadline
                    .checked_sub(credential_deadline_now_ns()?)
                    .filter(|remaining| *remaining > 0)
                    .ok_or(super::admission::UnlockFailure::Expired)?;
                instant
                    .checked_add(Duration::from_nanos(remaining as u64))
                    .ok_or_else(|| anyhow::anyhow!("invalid credential unlock deadline"))
            })
            .transpose()?;
        let lease = UnlockLease {
            token,
            expires_at,
            cancel: Default::default(),
            owner: vm.owner_id.clone(),
            process_start: row.process_start,
        };
        self.credential_runtime
            .leases
            .lock()
            .await
            .insert(key, lease.clone());
        self.schedule_credential_expiry(&vm.id, identity, &lease);
        Ok(())
    }

    pub(super) fn schedule_credential_expiry(&self, vm: &str, identity: &str, lease: &UnlockLease) {
        let Some(deadline) = lease.expires_at else {
            return;
        };
        let runtime = self.clone();
        let (vm, identity, lease) = (vm.to_owned(), identity.to_owned(), lease.clone());
        tokio::spawn(async move {
            tokio::select! {
                _ = lease.cancel.cancelled() => {},
                _ = async {
                    tokio::time::sleep_until(deadline.into()).await;
                    runtime.expire_credential_unlock(&lease.owner, &vm, &identity, &lease.token).await;
                } => {},
            }
        });
    }
}

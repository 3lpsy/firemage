use super::state::{Credentials, UnlockLease};
use crate::CredentialRuntime;
use std::time::Instant;

impl CredentialRuntime {
    // The caller holds managed-identities; VM state locks serialize lease publication with stop.
    pub(super) async fn register_credential_unlock(
        &self,
        owner: &str,
        identity: &str,
        vms: &[firemage_orm::vms::Model],
        expires_at: Option<Instant>,
    ) -> anyhow::Result<Vec<UnlockLease>> {
        let mut states = Vec::with_capacity(vms.len());
        for vm in vms {
            states.push(self.lock(&format!("credential-state:{}", vm.id)).await);
            let current = firemage_queries::vm(self.db(), owner, &vm.id).await?;
            firemage_errors::ensure_state!(
                current.state == "running" && current.process_start == vm.process_start,
                "VM changed while unlocking its credential; retry for the current VM run"
            );
        }
        let runs = self.credential_runtime.runs.lock().await;
        firemage_errors::ensure_state!(
            vms.iter()
                .all(|vm| runs.get(&vm.id).is_some_and(|run| !run.is_cancelled())),
            "VM credential access is stopping or not ready; retry once the VM is running"
        );
        let registered: Vec<_> = vms
            .iter()
            .map(|vm| UnlockLease {
                token: uuid::Uuid::new_v4().to_string(),
                cancel: tokio_util::sync::CancellationToken::new(),
                owner: owner.into(),
                process_start: vm.process_start.clone().unwrap_or_default(),
                expires_at,
            })
            .collect();
        let expires_at_ns = super::restrictions::persistent_deadline(expires_at)?;
        let durable: Vec<_> = vms
            .iter()
            .zip(&registered)
            .map(|(vm, lease)| firemage_queries::CredentialRestriction {
                vm_id: vm.id.clone(),
                process_start: lease.process_start.clone(),
                unlock: Some(firemage_queries::CredentialUnlock {
                    token: lease.token.clone(),
                    expires_at_ns,
                }),
            })
            .collect();
        firemage_queries::set_credential_restrictions(self.db(), owner, identity, &durable).await?;
        let mut locked = self.credential_runtime.locked.lock().await;
        let mut leases = self.credential_runtime.leases.lock().await;
        for (vm, lease) in vms.iter().zip(&registered) {
            let key = (vm.id.clone(), identity.to_owned());
            locked.remove(&key);
            if let Some(previous) = leases.insert(key, lease.clone()) {
                previous.cancel.cancel();
            }
            self.schedule_credential_expiry(&vm.id, identity, lease);
        }
        Ok(registered)
    }

    // Authority belongs to the VM run, so worker replacement cannot remove its deadline.
    pub(super) async fn credential_unlock_lease(
        &self,
        vm: &firemage_orm::vms::Model,
        identity: &str,
        supplied: Option<&UnlockLease>,
    ) -> anyhow::Result<Option<UnlockLease>> {
        self.restore_credential_restriction(vm, identity).await?;
        let key = (vm.id.clone(), identity.to_owned());
        firemage_errors::ensure_state!(
            !self.credential_runtime.locked.lock().await.contains(&key),
            "credential is locked for this VM"
        );
        let lease = self
            .credential_runtime
            .leases
            .lock()
            .await
            .get(&key)
            .cloned();
        if let Some(lease) = &lease {
            firemage_errors::ensure_state!(
                lease.owner == vm.owner_id
                    && lease.process_start == vm.process_start.clone().unwrap_or_default(),
                "credential unlock belongs to a previous VM run"
            );
            firemage_errors::ensure_state!(
                lease
                    .expires_at
                    .is_none_or(|deadline| deadline > Instant::now()),
                "credential unlock expired; unlock it again to restore access"
            );
        }
        firemage_errors::ensure_state!(
            supplied.is_none_or(|supplied| lease
                .as_ref()
                .is_some_and(|lease| lease.token == supplied.token)),
            "credential unlock changed before activation; retry the latest unlock"
        );
        Ok(lease)
    }

    pub(super) async fn expire_credential_unlock(
        &self,
        owner: &str,
        vm: &str,
        identity: &str,
        token: &str,
    ) {
        let _catalog = self.lock("managed-identities").await;
        let key = (vm.to_owned(), identity.to_owned());
        {
            let mut locked = self.credential_runtime.locked.lock().await;
            let mut leases = self.credential_runtime.leases.lock().await;
            if !leases.get(&key).is_some_and(|lease| {
                lease.owner == owner
                    && lease.token == token
                    && lease
                        .expires_at
                        .is_some_and(|deadline| deadline <= Instant::now())
            }) {
                return;
            }
            locked.insert(key.clone());
            leases.remove(&key);
        }
        let _ = self.fence_identity(owner, identity, &[vm.to_owned()]).await;
    }
}

impl Credentials {
    pub(super) async fn retain_unlock_leases(&self, keep: impl Fn(&str, &str) -> bool) {
        self.leases.lock().await.retain(|(vm, identity), lease| {
            let retained = keep(vm, identity);
            if !retained {
                lease.cancel.cancel();
            }
            retained
        });
    }
}

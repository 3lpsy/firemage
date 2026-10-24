use super::state::Active;
use crate::Runtime;
use firemage_wire::{IdentityPurpose, VmSpec};

impl Runtime {
    pub(super) async fn insert_credential_worker(
        &self,
        vm: &firemage_orm::vms::Model,
        token: &tokio_util::sync::CancellationToken,
        active: Active,
    ) -> bool {
        let state = self.lock(&format!("credential-state:{}", vm.id)).await;
        if token.is_cancelled() {
            drop(state);
            active.worker.stop().await;
            return false;
        }
        self.observe_credential_worker(
            vm,
            &active.metadata,
            &active.worker,
            active.run.clone(),
            active.expires_at,
            active.trust_generations.clone(),
        );
        let key = (
            active.vm.clone(),
            active.identity.clone(),
            active.require_host_bound,
        );
        let previous = self
            .credential_runtime
            .active
            .lock()
            .await
            .insert(key, active);
        drop(state);
        if let Some(previous) = previous {
            previous.worker.stop().await;
        }
        true
    }

    pub(super) async fn ensure_credential_publication(
        &self,
        active: &Active,
    ) -> anyhow::Result<()> {
        self.ensure_resource_owner(&active.owner).await?;
        let vm = firemage_queries::vm(&self.db, &active.owner, &active.vm).await?;
        anyhow::ensure!(
            vm.state == "running"
                && vm.process_start.as_deref() == Some(&active.process_start)
                && vm
                    .pid
                    .is_some_and(|pid| crate::process::is_alive(pid, &active.process_start)),
            "VM changed during credential activation"
        );
        let identity = self
            .managed_identity_runtime(&active.owner, &active.identity)
            .await?;
        anyhow::ensure!(
            identity.enabled && identity.generation == active.generation,
            "credential changed during activation"
        );
        let now = firemage_queries::now();
        anyhow::ensure!(
            identity
                .active
                .certificate
                .as_ref()
                .is_none_or(|cert| cert.valid_after <= now && now < cert.valid_before),
            "credential certificate expired during activation"
        );
        anyhow::ensure!(
            active
                .expires_at
                .is_none_or(|deadline| deadline > std::time::Instant::now()),
            "credential unlock expired during activation"
        );
        anyhow::ensure!(
            !self
                .credential_runtime
                .locked
                .lock()
                .await
                .contains(&(active.vm.clone(), active.identity.clone())),
            "credential was locked during activation"
        );
        let lease = self
            .credential_unlock_lease(&vm, &active.identity, None)
            .await?;
        anyhow::ensure!(
            active.unlock_token.as_deref() == lease.as_ref().map(|lease| lease.token.as_str()),
            "credential unlock changed during activation"
        );
        let (revision, _) =
            firemage_queries::identity_bindings(&self.db, &active.owner, &active.vm).await?;
        anyhow::ensure!(
            revision == active.binding_revision,
            "credential grants changed during activation"
        );
        for (id, generation) in &active.trust_generations {
            anyhow::ensure!(
                self.server_trust(&active.owner, id).await?.generation == *generation,
                "server trust changed during activation"
            );
        }
        if identity.purpose == IdentityPurpose::HttpsClient {
            let spec: VmSpec = serde_json::from_str(&vm.spec)?;
            let policy = self.effective_egress(&active.owner, &spec).await?;
            anyhow::ensure!(
                super::loading::tls_configuration_hash(&policy, &active.identity)?
                    == active.configuration_hash,
                "HTTPS credential targets changed during activation"
            );
        }
        let count = self
            .credential_runtime
            .active
            .lock()
            .await
            .values()
            .filter(|other| {
                other.vm == active.vm
                    && other.worker.is_alive()
                    && !(other.identity == active.identity
                        && other.require_host_bound == active.require_host_bound)
            })
            .count();
        let limit = self
            .config
            .credential_workers
            .clone()
            .unwrap_or_default()
            .max_workers_per_vm;
        if count >= limit {
            return Err(super::state::Capacity.into());
        }
        Ok(())
    }
    pub(crate) fn schedule_credentials_refresh(&self, vm: &firemage_orm::vms::Model) {
        let runtime = self.clone();
        let vm = vm.clone();
        crate::spawn_operation(async move {
            runtime.refresh_credentials_vm(&vm, None).await;
        });
    }
}

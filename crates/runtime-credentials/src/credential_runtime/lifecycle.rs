use crate::CredentialRuntime;
use std::collections::BTreeSet;
use tracing::Instrument;

impl CredentialRuntime {
    pub(crate) async fn rebase_identity_metadata(
        &self,
        owner: &str,
        id: &str,
        updated: &firemage_wire::ManagedIdentity,
    ) {
        for active in self
            .credential_runtime
            .active
            .lock()
            .await
            .values_mut()
            .filter(|active| active.owner == owner && active.identity == id)
        {
            active.generation = updated.generation;
            active.metadata = updated.clone();
        }
    }

    pub async fn fence_vm_tls_credentials(
        &self,
        vm: &str,
        proposed: &Option<firemage_wire::EgressPolicy>,
    ) {
        self.drain_credential_workers(|active| {
            active.vm == vm
                && matches!(active.worker, super::state::Worker::Tls(_))
                && super::loading::tls_configuration_hash(proposed, &active.identity)
                    .map_or(true, |hash| hash != active.configuration_hash)
        })
        .await;
    }
    pub(crate) async fn stop_credential_workers(&self, vm: &str) {
        self.drain_credential_workers(|active| active.vm == vm)
            .await;
    }
    pub(super) async fn drain_credential_workers(
        &self,
        matches: impl Fn(&super::state::Active) -> bool,
    ) {
        let workers = {
            let active = self.credential_runtime.active.lock().await;
            active
                .iter()
                .filter(|(_, active)| matches(active))
                .map(|(key, active)| (key.clone(), active.instance.clone(), active.worker.clone()))
                .collect::<Vec<_>>()
        };
        let stops = workers
            .iter()
            .map(|(_, _, worker)| {
                let worker = worker.clone();
                tokio::spawn(async move { worker.stop().await })
            })
            .collect::<Vec<_>>();
        for stop in stops {
            let _ = stop.await;
        }
        let mut active = self.credential_runtime.active.lock().await;
        for (key, instance, _) in workers {
            let (vm, identity, _) = &key;
            tracing::info!(vm = %vm, log_source = "credentials", identity = %identity, "credential worker stopped");
            if active
                .get(&key)
                .is_some_and(|active| active.instance == instance)
            {
                active.remove(&key);
            }
        }
    }
    pub async fn credentials_vm_stopped(&self, vm: &str) {
        if let Some(token) = self.credential_runtime.runs.lock().await.remove(vm) {
            token.cancel();
            tracing::info!(vm, log_source = "credentials", "credentials stopped");
        }
        let _state = self.lock(&format!("credential-state:{vm}")).await;
        self.credential_runtime.projections.lock().await.remove(vm);
        self.credential_runtime
            .failures
            .lock()
            .await
            .retain(|(id, _, _), _| id != vm);
        self.credential_runtime
            .locked
            .lock()
            .await
            .retain(|(id, _)| id != vm);
        self.credential_runtime
            .retain_unlock_leases(|id, _| id != vm)
            .await;
        self.stop_credential_workers(vm).await;
        if let Some(manager) = self.host.platform().started_egress() {
            // Keep fenced listeners reserved until resume replaces them or post-stop teardown retires them.
            let _ = manager
                .fence_broker_group(vm, Some(firemage_egress_proxy::BrokerGroup::Credentials))
                .await;
        }
    }
    pub async fn credentials_vm_started(&self, vm: &firemage_orm::vms::Model) {
        let _state = self.lock(&format!("credential-state:{}", vm.id)).await;
        let mut runs = self.credential_runtime.runs.lock().await;
        if runs.contains_key(&vm.id) {
            return;
        }
        let token = tokio_util::sync::CancellationToken::new();
        runs.insert(vm.id.clone(), token.clone());
        drop(runs);
        let runtime = self.clone();
        let vm = vm.clone();
        // The refresh loop's events belong to this VM's log for as long as it runs.
        let span = tracing::info_span!("vm", vm = %vm.id, log_source = "credentials");
        span.in_scope(|| tracing::info!("credentials started"));
        tokio::spawn(
            async move {
                loop {
                    tokio::select! {_=token.cancelled()=>break,_=runtime.refresh_credentials_vm(&vm,None)=>{}}
                    tokio::select! {_=token.cancelled()=>break,_=tokio::time::sleep(std::time::Duration::from_secs(5))=>{}}
                }
            }
            .instrument(span),
        );
    }
    pub(crate) async fn fence_identity(
        &self,
        owner: &str,
        identity: &str,
        vms: &[String],
    ) -> anyhow::Result<()> {
        self.drain_credential_workers(|active| {
            active.owner == owner
                && active.identity == identity
                && (vms.is_empty() || vms.contains(&active.vm))
        })
        .await;
        Ok(())
    }
    pub(crate) async fn fence_server_trust(&self, owner: &str, trust: &str) -> anyhow::Result<()> {
        self.drain_credential_workers(|active| {
            active.owner == owner && active.trust_generations.contains_key(trust)
        })
        .await;
        Ok(())
    }
    pub(crate) async fn refresh_identity_vms(
        &self,
        owner: &str,
        identity: &str,
    ) -> anyhow::Result<()> {
        let bindings = firemage_queries::identity_uses(self.db(), owner, identity).await?;
        for vm in bindings
            .into_iter()
            .map(|binding| binding.vm_id)
            .collect::<BTreeSet<_>>()
        {
            if let Ok(row) = firemage_queries::vm(self.db(), owner, &vm).await {
                self.refresh_credentials_vm(&row, None).await;
            }
        }
        Ok(())
    }
    pub(crate) async fn refresh_server_trust_vms(
        &self,
        owner: &str,
        _trust: &str,
    ) -> anyhow::Result<()> {
        let vms = firemage_queries::vms(self.db(), Some(owner)).await?;
        for vm in vms {
            self.refresh_credentials_vm(&vm, None).await;
        }
        Ok(())
    }
    pub async fn fence_owner_credentials(&self, owner: &str) -> anyhow::Result<()> {
        self.drain_credential_workers(|active| active.owner == owner)
            .await;
        Ok(())
    }
    pub async fn shutdown_credentials(&self) {
        let vms = self
            .credential_runtime
            .runs
            .lock()
            .await
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        for vm in vms {
            self.credentials_vm_stopped(&vm).await;
        }
    }
}

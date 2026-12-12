use super::{
    relay::Relay,
    state::{PublishedProjection, Worker},
};
use crate::CredentialRuntime;
use firemage_guest_control_protocol::{
    Command, CredentialProjection, CredentialProjections, Request, VERSION,
};
use firemage_wire::*;
use std::sync::Arc;
pub(super) const BROKER_PORT: u16 = firemage_network_types::CREDENTIAL_BROKER_PORT;
impl CredentialRuntime {
    pub(super) async fn publish_credential_access(
        &self,
        vm: &firemage_orm::vms::Model,
        spec: &VmSpec,
        revision: u64,
        cancel: tokio_util::sync::CancellationToken,
    ) -> anyhow::Result<()> {
        let _state = self.lock(&format!("credential-state:{}", vm.id)).await;
        if cancel.is_cancelled() {
            return Ok(());
        }
        let (current_revision, bindings) =
            firemage_queries::identity_bindings(self.db(), &vm.owner_id, &vm.id).await?;
        if current_revision != revision {
            return Ok(());
        }
        let has_history = self
            .is_credential_projection_reconciliation_needed(vm, revision)
            .await;
        if bindings.is_empty() && !has_history {
            return Ok(());
        }
        let attachment = spec.network.as_ref().ok_or_else(|| {
            firemage_errors::conflict!("credentials require a managed VM network")
        })?;
        let network: NetworkSpec = serde_json::from_str(
            &firemage_queries::network(self.db(), &vm.owner_id, &attachment.network)
                .await?
                .spec,
        )?;
        let identity = network.identity(attachment)?;
        let gateway = identity
            .pairs()
            .first()
            .ok_or_else(|| anyhow::anyhow!("VM network has no gateway"))?
            .gateway();
        let policy = self
            .host
            .platform()
            .effective_egress(&vm.owner_id, spec)
            .await?;
        let mut projections = Vec::new();
        let mut published_workers = std::collections::BTreeMap::new();
        let mut groups = std::collections::HashSet::new();
        let mut failed = std::collections::HashSet::new();
        for binding in bindings {
            let input: IdentityBindingInput = serde_json::from_str(&binding.spec)?;
            if !input.enabled || input.purpose == IdentityPurpose::HttpsClient {
                continue;
            }
            let group = (
                vm.id.clone(),
                input.identity_id.clone(),
                input.ssh.as_ref().is_none_or(|ssh| ssh.require_host_bound),
            );
            groups.insert(group.clone());
            let worker = self
                .credential_runtime
                .active
                .lock()
                .await
                .values()
                .find(|active| {
                    active.vm == vm.id
                        && active.owner == vm.owner_id
                        && active.bindings.contains(&binding.id)
                        && matches!(active.worker, Worker::Ssh(_))
                        && active.worker.is_alive()
                })
                .map(|active| active.instance.clone());
            let Some(worker) = worker else {
                continue;
            };
            let credential = self
                .managed_identity_runtime(&vm.owner_id, &input.identity_id)
                .await?;
            let (known_hosts, host, port, ssh_transport, remote_user, strict) =
                if let Some(ssh) = &input.ssh {
                    let trust = self.server_trust(&vm.owner_id, &ssh.trust_id).await?;
                    let TrustConfiguration::Ssh { host, port, .. } = &trust.configuration else {
                        anyhow::bail!("SSH server trust required");
                    };
                    let proxy = self
                        .credential_ssh_proxy(&vm.owner_id, &trust.configuration)
                        .await?;
                    let transport = match super::ssh_transport::endpoint(
                        policy.as_ref(),
                        &trust.configuration,
                        gateway,
                        proxy.as_ref(),
                    ) {
                        Ok(transport) => transport,
                        Err(error) => {
                            failed.insert(group.clone());
                            self.credential_runtime.failures.lock().await.insert(
                                (
                                    vm.id.clone(),
                                    input.identity_id.clone(),
                                    ssh.require_host_bound,
                                ),
                                super::state::Failure {
                                    projection: true,
                                    detail: error.to_string(),
                                    status: IdentityStatus::Unavailable,
                                    next_retry_at: None,
                                },
                            );
                            continue;
                        }
                    };
                    let material = self
                        .credential_public(&vm.owner_id, &trust.public_material, "server-trust")
                        .await?
                        .unwrap_or_default();
                    (
                        super::ssh_transport::known_hosts(&trust.configuration, &material)?,
                        Some(super::ssh_transport::host_alias(host)),
                        *port,
                        Some(transport),
                        ssh.remote_users.first().cloned(),
                        ssh.require_host_bound,
                    )
                } else {
                    (String::new(), None, 22, None, None, true)
                };
            published_workers.insert(binding.id.clone(), worker);
            projections.push(CredentialProjection {
                binding: binding.id.parse()?,
                alias: input.alias,
                user: spec
                    .web_terminal
                    .as_ref()
                    .and_then(|terminal| terminal.user.clone())
                    .unwrap_or_else(|| "root".into()),
                public_key: self
                    .credential_public(
                        &vm.owner_id,
                        &credential.active.public_material,
                        "public-key",
                    )
                    .await?
                    .unwrap_or_default(),
                certificate: self
                    .credential_public(
                        &vm.owner_id,
                        &credential.active.public_material,
                        "certificate",
                    )
                    .await?,
                known_hosts,
                host,
                port,
                ssh_transport,
                remote_user,
                require_host_bound: strict,
                configure_git: input.configure_git,
            });
        }
        self.credential_runtime
            .failures
            .lock()
            .await
            .retain(|key, failure| {
                !failure.projection || !groups.contains(key) || failed.contains(key)
            });
        if projections.is_empty() && !has_history {
            return Ok(());
        }
        let projections = CredentialProjections {
            gateway,
            broker_port: BROKER_PORT,
            bindings: projections,
        };
        let desired = PublishedProjection {
            process_start: vm.process_start.clone().unwrap_or_default(),
            revision,
            configuration: serde_json::to_string(&projections)?,
            workers: published_workers,
        };
        if self
            .ensure_credential_projection_pending(&vm.id, &desired)
            .await
            == super::projection_cache::ProjectionUpdate::Unchanged
        {
            return Ok(());
        }
        let run = firemage_queries::active_run(self.db(), &vm.owner_id, &vm.id)
            .await?
            .map(|run| run.id);
        let routes = if projections.bindings.is_empty() {
            Vec::new()
        } else {
            vec![
                firemage_egress_proxy::BrokerRoute::new(
                    BROKER_PORT,
                    revision.max(1),
                    run.clone(),
                    Arc::new(Relay {
                        vm: vm.id.clone(),
                        owner: vm.owner_id.clone(),
                        run,
                        revision: revision.max(1),
                        process_start: vm.process_start.clone().unwrap_or_default(),
                        db: self.db().clone(),
                        authority: self.host.resource_owner_authority()?,
                        state: self.credential_runtime.clone(),
                        cancel: cancel.clone(),
                    }),
                )?
                .with_group(firemage_egress_proxy::BrokerGroup::Credentials),
            ]
        };
        if !self.host.platform().is_managed_control_boot(vm) {
            return Err(firemage_errors::conflict!(
                "restart this VM with guest_agent enabled to project SSH credentials"
            ));
        }
        let request = Request {
            version: VERSION,
            request_id: uuid::Uuid::new_v4().to_string(),
            expected_generation: 0,
            generation: 0,
            command: Command::Credentials { projections },
        };
        tokio::select! {result=self.host.platform().guest_control_response(vm,spec,&request)=>{result?;},_=cancel.cancelled()=>{return Err(firemage_errors::conflict!("VM stopped while credentials were activating"));}}
        if self
            .publish_credential_broker(&vm.id, identity, routes, &cancel)
            .await?
            .is_none()
        {
            return Ok(());
        }
        self.credential_runtime
            .projections
            .lock()
            .await
            .insert(vm.id.clone(), Some(desired));
        Ok(())
    }
}

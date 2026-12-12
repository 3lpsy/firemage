use crate::Runtime;
use anyhow::Context;
use firemage_errors::ExpectedContext;
use firemage_wire::{EgressPolicy, EnvironmentValue, NetworkPolicy, NetworkSpec, VmSpec};
use std::sync::Arc;

impl Runtime {
    pub async fn secrets(&self) -> anyhow::Result<&firemage_secrets::Vault> {
        self.secrets
            .get_or_try_init(|| async {
                let transport = firemage_secrets::VaultHttpTransport::new(
                    self.config
                        .outbound_private_hosts
                        .clone()
                        .unwrap_or_default(),
                );
                let vault = firemage_secrets::Vault::new(self.db.clone(), &self.config.data_dir())
                    .await?
                    .with_remote(
                        Arc::new(transport),
                        self.config
                            .outbound_dns_delegations
                            .clone()
                            .unwrap_or_default(),
                    );
                Ok::<_, anyhow::Error>(if self.local_resource_actor.is_some() {
                    vault.with_direct_owner()
                } else {
                    vault
                })
            })
            .await
    }
    pub async fn egress(&self) -> anyhow::Result<&firemage_egress_proxy::EgressManager> {
        self.egress
            .get_or_try_init(|| async {
                firemage_egress_proxy::EgressManager::new_with_sink(
                    self.config.data_dir().join("egress"),
                    Arc::new(firemage_runtime_netmon::RuntimeSink {
                        captures: self.captures.clone(),
                    }),
                )
                .await?
                .with_socks_udp_grants(Arc::new(crate::socks_network::Grants))?
                .with_client_identities(self.credentials().tls_connector()?)
            })
            .await
    }
    pub async fn effective_egress(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<Option<EgressPolicy>> {
        self.compose_egress(owner, spec, None, None, true).await
    }
    pub(crate) async fn is_restricted_network(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<bool> {
        let Some(attachment) = &spec.network else {
            return Ok(false);
        };
        let row = firemage_queries::network(&self.db, owner, &attachment.network).await?;
        let network: NetworkSpec = serde_json::from_str(&row.spec)?;
        Ok(matches!(network.policy, NetworkPolicy::FiremageOnly))
    }
    pub async fn ensure_raw_request(
        &self,
        row: &firemage_orm::vms::Model,
        input: &firemage_wire::RawRequest,
    ) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(
            input.method == "GET"
                || !(input.path == "/boot-source" || input.path.starts_with("/boot-source/")),
            "raw boot-source mutations are disabled; select a kernel through the VM configuration"
        );
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        crate::memory_reclaim::ensure_raw_request(&spec, input)?;

        firemage_errors::ensure_valid!(
            spec.mounts.is_empty()
                || input.method == "GET"
                || !["/actions", "/vm", "/snapshot", "/vsock"]
                    .iter()
                    .any(|prefix| input.path == *prefix
                        || input.path.starts_with(&format!("{prefix}/"))),
            "mounted VMs require managed lifecycle operations"
        );
        if input.method != "GET"
            && let Some(binding) = firemage_queries::hardware_row(&self.db, &row.id).await?
            && !serde_json::from_str::<firemage_wire::HardwareGrants>(&binding.desired)?
                .grants
                .is_empty()
        {
            firemage_errors::ensure_valid!(
                ![
                    "/actions",
                    "/vm",
                    "/snapshot",
                    "/vsock",
                    "/network-interfaces"
                ]
                .iter()
                .any(|path| input.path == *path || input.path.starts_with(&format!("{path}/"))),
                "VMs with hardware grants require managed lifecycle and network operations"
            );
        }
        if input.method != "GET"
            && !firemage_queries::identity_bindings(&self.db, &row.owner_id, &row.id)
                .await?
                .1
                .is_empty()
        {
            firemage_errors::ensure_valid!(
                ![
                    "/actions",
                    "/vm",
                    "/snapshot",
                    "/vsock",
                    "/network-interfaces"
                ]
                .iter()
                .any(|path| input.path == *path || input.path.starts_with(&format!("{path}/"))),
                "VMs with credential grants require managed lifecycle and network operations"
            );
        }
        let is_unrestricted = self.config.allow_unrestricted_raw_api == Some(true)
            && match spec.security.mode {
                firemage_wire::IsolationMode::Jailed => false,
                firemage_wire::IsolationMode::Trusted => {
                    self.config.allow_trusted_vms == Some(true)
                }
                firemage_wire::IsolationMode::External => {
                    self.config.allow_external_vms == Some(true)
                }
            };
        if input.method != "GET" && !is_unrestricted {
            firemage_errors::ensure_valid!(
                matches!(
                    (input.method.as_str(), input.path.as_str()),
                    ("PUT", "/mmds" | "/actions" | "/balloon")
                        | (
                            "PATCH",
                            "/mmds" | "/vm" | "/balloon" | "/balloon/statistics"
                        )
                ),
                "raw host resource mutations require trusted/external mode and host allow_unrestricted_raw_api; jailed VMs always require managed configuration"
            );
        }
        if input.method != "GET" && (input.path == "/mmds" || input.path.starts_with("/mmds/")) {
            firemage_errors::ensure_valid!(
                spec.network
                    .as_ref()
                    .is_some_and(|net| net.address.is_some()),
                "Native MMDS requires IPv4; use a dual-stack network for metadata."
            );
        }
        if input.method != "GET" && self.is_restricted_network(&row.owner_id, &spec).await? {
            firemage_errors::ensure_valid!(
                !["/network-interfaces", "/vsock", "/snapshot/load"]
                    .iter()
                    .any(|path| input.path == *path || input.path.starts_with(&format!("{path}/"))),
                "Firemage-only networking requires managed network configuration; raw NIC, vsock and snapshot loading are unavailable"
            );
        }
        Ok(())
    }
    pub(crate) async fn validate_dependencies(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        if let Some(attachment) = &spec.network {
            let row = firemage_queries::network(&self.db, owner, &attachment.network).await?;
            let network: NetworkSpec = serde_json::from_str(&row.spec)?;
            network.identity(attachment)?;
            firemage_errors::ensure_valid!(
                spec.metadata.is_none() || attachment.address.is_some(),
                "Native MMDS requires IPv4; use a dual-stack network for metadata."
            );
        }
        self.validate_mount_dependencies(owner, spec).await?;
        self.validate_service_dependencies(owner, spec).await?;
        self.validate_registry_dependencies(owner, spec).await?;
        self.assets()
            .validate_asset_attachments(owner, spec)
            .await?;
        self.validate_secret_attachments(owner, spec).await?;
        if self.is_restricted_network(owner, spec).await? {
            firemage_errors::ensure_valid!(
                spec.socket.is_none(),
                "Firemage-only networking requires a managed VM"
            );
        }
        if let Some(policy) = self.compose_egress(owner, spec, None, None, false).await? {
            self.validate_policy_references(owner, &policy).await?;
            policy.validate()?;
            self.credentials()
                .ensure_egress_credentials(owner, &policy)
                .await?;
            let net = spec.network.as_ref().expected(
                firemage_errors::Kind::Invalid,
                "egress requires a Firemage-only network",
            )?;
            let row = firemage_queries::network(&self.db, owner, &net.network).await?;
            let net: NetworkSpec = serde_json::from_str(&row.spec)?;
            firemage_errors::ensure_valid!(
                matches!(net.policy, NetworkPolicy::FiremageOnly),
                "egress requires a Firemage-only network"
            );
            for name in policy.secret_names() {
                firemage_queries::secret(&self.db, owner, name)
                    .await
                    .expected(
                        firemage_errors::Kind::Invalid,
                        "referenced egress secret is unavailable",
                    )?;
            }
        }
        for value in spec.environment.values() {
            if let EnvironmentValue::Secret { secret } = value {
                firemage_queries::secret(&self.db, owner, secret)
                    .await
                    .expected(
                        firemage_errors::Kind::Invalid,
                        "referenced environment secret is unavailable",
                    )?;
            }
        }
        Ok(())
    }
    pub(crate) async fn register_egress(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        network: &NetworkSpec,
    ) -> anyhow::Result<()> {
        self.validate_dependencies(&row.owner_id, spec).await?;
        self.register_egress_routes(row, spec, network).await
    }
    #[tracing::instrument(name = "vm", skip_all, fields(vm = %row.id, log_source = "egress"))]
    pub(crate) async fn register_egress_routes(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        network: &NetworkSpec,
    ) -> anyhow::Result<()> {
        self.ensure_runtime_network_identity(row, spec).await?;
        if let Some(policy) = self.effective_egress(&row.owner_id, spec).await? {
            self.hardware()
                .ensure_hardware_ports(&row.id, Some(&policy))
                .await?;
            firemage_errors::ensure_valid!(
                matches!(network.policy, NetworkPolicy::FiremageOnly),
                "egress requires a Firemage-only network"
            );
            let net = spec.network.as_ref().context("missing egress network")?;
            self.egress()
                .await?
                .register_network(
                    &row.id,
                    network.identity(net)?,
                    policy.clone(),
                    self.egress_secrets(&row.owner_id).await?,
                    self.resolve_unix_grants(&row.owner_id, Some(&policy))?,
                )
                .await?;
        }
        Ok(())
    }
    pub(crate) async fn unregister_egress(&self, id: &str) {
        let _ = self.hardware().stop_hardware_services(id).await;
        let _ports = self.lock(&format!("broker-ports:{id}")).await;
        if let Some(manager) = self.egress.get() {
            manager.unregister(id).await;
        }
    }
    pub async fn is_egress_active(&self, id: &str) -> bool {
        if let Some(manager) = self.egress.get() {
            manager.is_egress_registered(id).await
        } else {
            false
        }
    }
}

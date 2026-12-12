use crate::Runtime;
use firemage_orm::{networks, vms};
use firemage_runtime_host::{
    Core, Egress, Guests, Locks, Networks, OperationPermit, Resources, Vms,
};
use firemage_wire::{EgressPolicy, VmSpec};

// Carved subsystems see the runtime only through these traits; each delegates to its inherent method.
impl Runtime {
    pub fn assets(&self) -> firemage_runtime_file_assets::FileAssets<'_> {
        firemage_runtime_file_assets::FileAssets::new(self)
    }
    pub fn hardware(&self) -> firemage_runtime_hardware::HardwareBroker<'_> {
        firemage_runtime_hardware::HardwareBroker::new(self, &self.hardware)
    }
    pub fn netmon(&self) -> firemage_runtime_netmon::Netmon<'_> {
        firemage_runtime_netmon::Netmon::new(self, &self.captures)
    }
}

#[async_trait::async_trait]
impl Core for Runtime {
    fn db(&self) -> &firemage_queries::DatabaseConnection {
        &self.db
    }
    fn config(&self) -> &firemage_config::Server {
        &self.config
    }
    fn locks(&self) -> &Locks {
        &self.locks
    }
    fn admit_operation(&self) -> anyhow::Result<OperationPermit> {
        Runtime::admit_operation(self)
    }
}

#[async_trait::async_trait]
impl Vms for Runtime {
    async fn ensure_stopped_process(&self, row: &vms::Model) -> anyhow::Result<()> {
        Runtime::ensure_stopped_process(self, row).await
    }
    fn ensure_live_update_active(&self, id: &str) -> anyhow::Result<()> {
        Runtime::ensure_live_update_active(self, id)
    }
    fn live_update_token(&self, id: &str) -> tokio_util::sync::CancellationToken {
        Runtime::live_update_token(self, id)
    }
    fn ensure_no_pending_update(&self, id: &str) -> anyhow::Result<()> {
        Runtime::ensure_no_pending_update(self, id)
    }
}

#[async_trait::async_trait]
impl Networks for Runtime {
    fn network_routing(&self) -> anyhow::Result<firemage_network::RoutingContext> {
        Runtime::network_routing(self)
    }
    async fn network_row(
        &self,
        owner: Option<&str>,
        name: &str,
    ) -> anyhow::Result<networks::Model> {
        Runtime::network_row(self, owner, name).await
    }
    async fn ensure_runtime_network_identity(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        Runtime::ensure_runtime_network_identity(self, row, spec).await
    }
    fn is_egress_recovery_pending(&self, row: &vms::Model) -> bool {
        Runtime::is_egress_recovery_pending(self, row)
    }
    fn mark_egress_pending(&self, id: &str) -> anyhow::Result<()> {
        Runtime::mark_egress_pending(self, id)
    }
    async fn fence_failed_network_update(&self, rows: &[vms::Model]) {
        Runtime::fence_failed_network_update(self, rows).await
    }
    async fn monitor_rules_for_replace(&self, id: &str) -> Option<firemage_network::MonitorRules> {
        self.netmon().monitor_rules_for_replace(id).await
    }
}

#[async_trait::async_trait]
impl Egress for Runtime {
    async fn effective_egress(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<Option<EgressPolicy>> {
        Runtime::effective_egress(self, owner, spec).await
    }
    async fn configured_egress(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<Option<EgressPolicy>> {
        Runtime::configured_egress(self, owner, spec).await
    }
    async fn egress(&self) -> anyhow::Result<&firemage_egress_proxy::EgressManager> {
        Runtime::egress(self).await
    }
    fn started_egress(&self) -> Option<&firemage_egress_proxy::EgressManager> {
        self.egress.get()
    }
}

#[async_trait::async_trait]
impl Guests for Runtime {
    async fn connect_guest(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
        port: u32,
    ) -> anyhow::Result<tokio::net::UnixStream> {
        Runtime::connect_guest(self, row, spec, port).await
    }
    async fn guest_control_status(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<firemage_guest_control_protocol::Status> {
        Runtime::guest_control_status(self, row, spec).await
    }
    async fn guest_control_response(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
        request: &firemage_guest_control_protocol::Request,
    ) -> anyhow::Result<firemage_guest_control_protocol::Response> {
        Runtime::guest_control_response(self, row, spec, request).await
    }
    fn is_managed_control_boot(&self, row: &vms::Model) -> bool {
        Runtime::is_managed_control_boot(self, row)
    }
}

#[async_trait::async_trait]
impl Resources for Runtime {
    async fn resource_client_captured(
        &self,
        owner: &str,
        connection: &firemage_wire::OutboundConnection,
        destination_ca: Option<String>,
        destination_ca_name: Option<&str>,
        secret_names: &[String],
    ) -> anyhow::Result<(
        firemage_outbound::RoutedClient,
        firemage_request_signing::ResolvedSecrets,
        firemage_queries::ResourceAuthorization,
    )> {
        Runtime::resource_client_captured(
            self,
            owner,
            connection,
            destination_ca,
            destination_ca_name,
            secret_names,
        )
        .await
    }
}

use firemage_orm::{networks, vms};
use firemage_queries::DatabaseConnection;
use firemage_runtime_host::{
    Core, Egress, Guests, Locks, Networks, OperationGate, OperationPermit, Resources, Vms,
};
use firemage_wire::{EgressPolicy, VmSpec};

type GuestBoots = std::collections::HashMap<String, (Option<i32>, Option<String>, bool)>;

/// A runtime stand-in for carved crates' tests: a real database, config, lock table and
/// admission. A callback only the runtime can answer panics, so a test never passes on a guess.
#[derive(Clone)]
pub struct TestHost {
    pub db: DatabaseConnection,
    pub config: firemage_config::Server,
    locks: Locks,
    operations: OperationGate,
    guest_boots: std::sync::Arc<std::sync::RwLock<GuestBoots>>,
    egress: std::sync::Arc<tokio::sync::OnceCell<firemage_egress_proxy::EgressManager>>,
}
impl TestHost {
    pub fn new(db: DatabaseConnection, config: firemage_config::Server) -> Self {
        Self {
            db,
            config,
            locks: Locks::default(),
            operations: OperationGate::default(),
            guest_boots: Default::default(),
            egress: Default::default(),
        }
    }
    pub fn restart(&self) -> Self {
        Self {
            guest_boots: self.guest_boots.clone(),
            ..Self::new(self.db.clone(), self.config.clone())
        }
    }

    /// Records the current process identity, so a stale boot cannot authorize its replacement.
    pub async fn record_guest_boot(&self, vm: &vms::Model, spec: &VmSpec) -> anyhow::Result<()> {
        let vm = firemage_queries::vm(&self.db, &vm.owner_id, &vm.id).await?;
        self.guest_boots
            .write()
            .map_err(|_| anyhow::anyhow!("guest boot table poisoned"))?
            .insert(vm.id, (vm.pid, vm.process_start, spec.is_provisioned()));
        Ok(())
    }
    pub async fn start_egress(&self) -> anyhow::Result<&firemage_egress_proxy::EgressManager> {
        self.egress
            .get_or_try_init(|| {
                firemage_egress_proxy::EgressManager::new(self.config.data_dir().join("egress"))
            })
            .await
    }
    /// Inserts a VM row with `spec` as given; `Runtime::define` normalizes and validates first.
    pub async fn define(&self, owner: &str, spec: VmSpec) -> anyhow::Result<vms::Model> {
        let socket = firemage_runtime_host_checks::socket_path(&self.config.data_dir());
        firemage_queries::insert_vm(
            &self.db,
            owner,
            &spec.name,
            serde_json::to_string(&spec)?,
            socket.to_string_lossy().into_owned(),
        )
        .await
    }
}

fn unprovided(callback: &str) -> ! {
    unimplemented!("{callback} is not provided by the test host")
}

#[async_trait::async_trait]
impl Core for TestHost {
    fn db(&self) -> &DatabaseConnection {
        &self.db
    }
    fn config(&self) -> &firemage_config::Server {
        &self.config
    }
    fn locks(&self) -> &Locks {
        &self.locks
    }
    fn admit_operation(&self) -> anyhow::Result<OperationPermit> {
        self.operations.enter()
    }
}

#[async_trait::async_trait]
impl Vms for TestHost {
    async fn ensure_stopped_process(&self, _: &vms::Model) -> anyhow::Result<()> {
        unprovided("ensure_stopped_process")
    }
    fn ensure_live_update_active(&self, _: &str) -> anyhow::Result<()> {
        unprovided("ensure_live_update_active")
    }
    fn live_update_token(&self, _: &str) -> tokio_util::sync::CancellationToken {
        unprovided("live_update_token")
    }
    /// The test host never stages a VM update, so none is ever pending.
    fn ensure_no_pending_update(&self, _: &str) -> anyhow::Result<()> {
        Ok(())
    }
}

#[async_trait::async_trait]
impl Networks for TestHost {
    fn network_routing(&self) -> anyhow::Result<firemage_network::RoutingContext> {
        unprovided("network_routing")
    }
    async fn network_row(&self, _: Option<&str>, _: &str) -> anyhow::Result<networks::Model> {
        unprovided("network_row")
    }
    async fn ensure_runtime_network_identity(
        &self,
        _: &vms::Model,
        _: &VmSpec,
    ) -> anyhow::Result<()> {
        unprovided("ensure_runtime_network_identity")
    }
    fn is_egress_recovery_pending(&self, _: &vms::Model) -> bool {
        unprovided("is_egress_recovery_pending")
    }
    fn mark_egress_pending(&self, _: &str) -> anyhow::Result<()> {
        unprovided("mark_egress_pending")
    }
    async fn fence_failed_network_update(&self, _: &[vms::Model]) {
        unprovided("fence_failed_network_update")
    }
    async fn monitor_rules_for_replace(&self, _: &str) -> Option<firemage_network::MonitorRules> {
        unprovided("monitor_rules_for_replace")
    }
}

#[async_trait::async_trait]
impl Egress for TestHost {
    async fn effective_egress(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<Option<EgressPolicy>> {
        self.configured_egress(owner, spec).await
    }
    async fn configured_egress(
        &self,
        _: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<Option<EgressPolicy>> {
        anyhow::ensure!(
            spec.egress.is_none() && spec.egress_policies.is_empty(),
            "test host has no egress policy catalog or route resolver"
        );
        Ok(None)
    }
    async fn egress(&self) -> anyhow::Result<&firemage_egress_proxy::EgressManager> {
        self.egress
            .get()
            .ok_or_else(|| anyhow::anyhow!("test egress manager has not been started"))
    }
    fn started_egress(&self) -> Option<&firemage_egress_proxy::EgressManager> {
        self.egress.get()
    }
}

#[async_trait::async_trait]
impl Guests for TestHost {
    async fn connect_guest(
        &self,
        _: &vms::Model,
        _: &VmSpec,
        _: u32,
    ) -> anyhow::Result<tokio::net::UnixStream> {
        unprovided("connect_guest")
    }
    async fn guest_control_status(
        &self,
        _: &vms::Model,
        _: &VmSpec,
    ) -> anyhow::Result<firemage_guest_control_protocol::Status> {
        unprovided("guest_control_status")
    }
    async fn guest_control_response(
        &self,
        _: &vms::Model,
        _: &VmSpec,
        _: &firemage_guest_control_protocol::Request,
    ) -> anyhow::Result<firemage_guest_control_protocol::Response> {
        unprovided("guest_control_response")
    }
    fn is_managed_control_boot(&self, vm: &vms::Model) -> bool {
        self.guest_boots.read().is_ok_and(|boots| {
            boots.get(&vm.id).is_some_and(|(pid, start, control)| {
                *control && pid.is_some() && *pid == vm.pid && *start == vm.process_start
            })
        })
    }
}

#[async_trait::async_trait]
impl Resources for TestHost {
    async fn resource_client_captured(
        &self,
        _: &str,
        _: &firemage_wire::OutboundConnection,
        _: Option<String>,
        _: Option<&str>,
        _: &[String],
    ) -> anyhow::Result<(
        firemage_outbound::RoutedClient,
        firemage_request_signing::ResolvedSecrets,
        firemage_queries::ResourceAuthorization,
    )> {
        unprovided("resource_client_captured")
    }
}

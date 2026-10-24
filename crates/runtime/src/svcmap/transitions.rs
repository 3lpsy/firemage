use crate::Runtime;
use firemage_wire::VmSpec;

impl Runtime {
    /// Reconnects the VM's hardware and service maps; logs its own failure, which most callers
    /// do not propagate.
    pub(crate) async fn services_vm_started(
        &self,
        row: &firemage_orm::vms::Model,
    ) -> anyhow::Result<()> {
        let started = self.start_vm_services(row).await;
        if let Err(error) = &started {
            tracing::warn!(vm = %row.id, error = %format_args!("{error:#}"), "service start hook failed");
        }
        started
    }

    async fn start_vm_services(&self, row: &firemage_orm::vms::Model) -> anyhow::Result<()> {
        self.credentials_vm_started(row).await;
        self.hardware_vm_started(row).await;
        if self.is_egress_recovery_pending(row) {
            self.services_vm_network_stopped(&row.id).await;
            return Ok(());
        }
        {
            let mut blocked = self
                .services
                .blocked_vms
                .lock()
                .expect("service blocked VMs");
            blocked.remove(&row.id);
        }
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let mut maps = std::collections::BTreeSet::new();
        for attachment in spec.services {
            maps.insert(attachment.service_map_id);
        }
        for map in maps {
            self.reconcile_service_map(&row.owner_id, &map).await?;
        }
        Ok(())
    }
    pub(crate) async fn services_vm_stopped(&self, id: &str) {
        self.credentials_vm_stopped(id).await;
        self.forget_network_receipt(id).await;
        let _ = self.stop_hardware_vm(id).await;
        self.services_vm_network_stopped(id).await;
    }
    pub(crate) async fn services_vm_network_stopped(&self, id: &str) {
        let _ = self.stop_hardware_services(id).await;
        self.services
            .blocked_vms
            .lock()
            .expect("service blocked VMs")
            .insert(id.into());
        let maps = self
            .services
            .maps
            .lock()
            .await
            .iter()
            .filter(|(_, map)| {
                map.session
                    .targets
                    .lock()
                    .expect("service targets")
                    .values()
                    .any(|target| target.vm_id == id)
            })
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for map in maps {
            let _configuration = self.lock(&format!("service-map:{map}")).await;
            let session = self
                .services
                .maps
                .lock()
                .await
                .get(&map)
                .map(|map| map.session.clone());
            if let Some(session) = session {
                session.revoke_vm(id).await;
            }
        }
    }
    pub(crate) async fn services_preflight(
        &self,
        owner: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        self.services
            .enabled
            .store(true, std::sync::atomic::Ordering::Release);
        self.validate_service_dependencies(owner, spec).await?;
        let ids = spec
            .services
            .iter()
            .map(|binding| binding.service_map_id.clone())
            .collect::<std::collections::BTreeSet<_>>();
        for id in ids {
            let running = self
                .services
                .maps
                .lock()
                .await
                .get(&id)
                .is_some_and(|map| map.worker.is_running());
            if !running {
                self.reconcile_service_map(owner, &id).await?;
            }
        }
        Ok(())
    }
    pub async fn shutdown_services(&self) {
        self.shutdown_credentials().await;
        self.services
            .enabled
            .store(false, std::sync::atomic::Ordering::Release);
        let ids = self
            .services
            .maps
            .lock()
            .await
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        for id in ids {
            self.stop_service_map(&id).await;
        }
    }
    pub async fn activate_services(&self) -> anyhow::Result<()> {
        for vm in firemage_queries::vms(&self.db, None).await? {
            if vm.state == "running" {
                self.credentials_vm_started(&vm).await;
            }
        }
        self.services
            .enabled
            .store(true, std::sync::atomic::Ordering::Release);
        self.recover_services().await
    }
    pub async fn recover_services(&self) -> anyhow::Result<()> {
        if !self
            .services
            .enabled
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Ok(());
        }
        let catalog = firemage_queries::service_maps_all(&self.db).await?;
        if catalog.is_empty() {
            return Ok(());
        }
        let mut failed = std::collections::BTreeSet::new();
        for vm in firemage_queries::vms(&self.db, None).await? {
            let document: serde_json::Value = serde_json::from_str(&vm.spec)?;
            if document
                .get("services")
                .and_then(|value| value.as_array())
                .is_none_or(|values| values.is_empty())
            {
                continue;
            }
            if self.is_egress_recovery_pending(&vm) {
                continue;
            }
            let spec: VmSpec = serde_json::from_str(&vm.spec)?;
            self.ensure_runtime_network_identity(&vm, &spec).await?;
            if spec.services.is_empty()
                || !matches!(vm.state.as_str(), "running" | "paused" | "ready")
            {
                continue;
            }
            let (Some(pid), Some(start)) = (vm.pid, vm.process_start.as_deref()) else {
                continue;
            };
            if !crate::process::is_alive(pid, start) {
                continue;
            }
            let Some(attachment) = &spec.network else {
                continue;
            };
            let row =
                firemage_queries::network(&self.db, &vm.owner_id, &attachment.network).await?;
            let network = serde_json::from_str(&row.spec)?;
            let ports = self
                .effective_egress(&vm.owner_id, &spec)
                .await?
                .map(|policy| policy.ports())
                .unwrap_or_default();
            let reset = firemage_network::replace_rules(&[firemage_network::RulesReplacement {
                routing: self.network_routing()?,
                id: vm.id.clone(),
                network,
                attachment: attachment.clone(),
                ports,
                monitor: self.monitor_rules_for_replace(&vm.id).await,
            }])
            .await;
            if let Err(error) = reset {
                let _ = firemage_network::suspend(&self.network_routing()?, &vm.id).await;
                for binding in spec.services {
                    failed.insert(binding.service_map_id.clone());
                    self.services.errors.lock().await.insert(
                        binding.service_map_id,
                        format!("service network recovery failed: {error}"),
                    );
                }
            }
        }
        for row in catalog {
            if failed.contains(&row.id) {
                continue;
            }
            if let Err(error) = self.reconcile_service_map(&row.owner_id, &row.id).await {
                tracing::warn!(service_map = %row.id, %error, "service listener recovery failed");
            }
        }
        Ok(())
    }
}

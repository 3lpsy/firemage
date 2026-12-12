use super::{
    monitoring::{EventWriter, Sink},
    relay::Relay,
    resolve::Resolved,
    state::Active,
};
use crate::HardwareBroker;
use anyhow::Context;
use firemage_hardware_broker::{
    bluetooth::{BluetoothAuthority, BluetoothGrant},
    usbmuxd::{UsbmuxdAuthority, UsbmuxdGrant},
};
use firemage_wire::{HardwareEndpoints, HardwareGrants, NetworkIdentity};
use std::sync::{Arc, atomic::AtomicBool};

impl HardwareBroker<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn start_hardware_generation(
        &self,
        vm: &firemage_orm::vms::Model,
        row: &firemage_orm::vm_hardware::Model,
        desired: &HardwareGrants,
        endpoints: HardwareEndpoints,
        identity: NetworkIdentity,
        run: Option<String>,
        resolved: Resolved,
    ) -> anyhow::Result<Active> {
        let generation = u64::try_from(row.generation)?;
        tracing::info!(vm = %vm.id, generation, "hardware attached");
        let recording = Arc::new(AtomicBool::new(desired.recording));
        let events = EventWriter::new(self.host.db().clone(), vm.owner_id.clone());
        let sink = Arc::new(Sink::new(
            self,
            vm.id.parse()?,
            run.as_ref().map(|id| id.parse()).transpose()?,
            generation,
            Some(&events),
            recording.clone(),
        ));
        let mut active = Active {
            owner: vm.owner_id.clone(),
            run: run.clone(),
            pid: vm.pid.context("missing hardware VM process")?,
            process_start: vm
                .process_start
                .clone()
                .context("missing hardware VM process identity")?,
            identity: identity.clone(),
            endpoints: endpoints.clone(),
            observations: resolved.observations(),
            grants: desired.grants.clone(),
            recording,
            usbmuxd: None,
            bluetooth: None,
            workers: Vec::new(),
            events: Some(events),
            claims: None,
            logs: Vec::new(),
        };
        // Generations count per VM, so the VM id keeps worker labels unique across VMs.
        let label = format!("{}-{generation}", vm.id);
        let bind = |kind| {
            firemage_logging::WorkerVms::bind(
                kind,
                label.as_str(),
                firemage_vm_log_layer::VmLogSource::Hardware,
                [&vm.id],
            )
        };
        let result = async {
            active.claims = Some(self.service_physical_claims(&resolved).await?);
            let counts = self
                .hardware
                .counts
                .lock()
                .await
                .entry(vm.id.clone())
                .or_default()
                .clone();
            let backends = self.hardware_backends().await?;
            let config = self.host.config().hardware.as_ref();
            let mut routes = Vec::new();
            if !resolved.usbmuxd.is_empty() {
                let config = config.context("usbmuxd host configuration is unavailable")?;
                let watcher = backends
                    .usbmuxd
                    .as_ref()
                    .context("usbmuxd backend is unavailable")?;
                let backend = watcher
                    .backend()
                    .context("usbmuxd backend is unavailable")?;
                let ids = firemage_queries::allocate_usbmuxd_ids(
                    self.host.db(),
                    &vm.owner_id,
                    &vm.id,
                    resolved.usbmuxd.len().try_into()?,
                )
                .await?;
                let grants = resolved
                    .usbmuxd
                    .into_iter()
                    .zip(ids)
                    .map(|((grant, observation), synthetic_id)| UsbmuxdGrant {
                        synthetic_id,
                        device_id: grant.device,
                        observation,
                    })
                    .collect();
                let authority = Arc::new(
                    UsbmuxdAuthority::new(grants, watcher.inventory.clone(), backend)?
                        .with_sink(sink.clone()),
                );
                watcher.register(&authority)?;
                active.logs.push(bind("usbmuxd"));
                let worker = Arc::new(
                    firemage_hardware_worker::spawn_usbmuxd(
                        config.uid,
                        config.gid,
                        generation,
                        &label,
                        authority.clone(),
                        authority.fence(),
                    )
                    .await?,
                );
                tracing::debug!(vm = %vm.id, generation, "usbmuxd worker started");
                active.usbmuxd = Some(authority);
                active.workers.push(worker.clone());
                routes.push(firemage_egress_proxy::BrokerRoute::new(
                    endpoints
                        .usbmuxd
                        .context("usbmuxd endpoint is not reserved")?,
                    generation,
                    run.clone(),
                    Arc::new(Relay {
                        vm: vm.id.clone(),
                        run: run.clone(),
                        generation,
                        worker,
                        counts: counts.clone(),
                        host_permits: self.hardware.permits.clone(),
                    }),
                )?);
            }
            if !resolved.bluetooth.is_empty() {
                let config = config.context("Bluetooth host configuration is unavailable")?;
                let watcher = backends
                    .bluetooth
                    .as_ref()
                    .context("Bluetooth backend is unavailable")?;
                let backend = watcher
                    .backend()
                    .context("Bluetooth backend is unavailable")?;
                let grants = resolved
                    .bluetooth
                    .into_iter()
                    .map(|(grant, observation)| BluetoothGrant {
                        device_id: grant.device,
                        observation,
                        access: grant.access,
                    })
                    .collect();
                let authority = Arc::new(
                    BluetoothAuthority::new(grants, watcher.inventory.clone(), backend)?
                        .with_sink(sink.clone()),
                );
                watcher.register(&authority)?;
                active.logs.push(bind("bluetooth"));
                let worker = Arc::new(
                    firemage_hardware_worker::spawn_bluetooth(
                        config.uid,
                        config.gid,
                        generation,
                        &label,
                        authority.clone(),
                    )
                    .await?,
                );
                tracing::debug!(vm = %vm.id, generation, "Bluetooth worker started");
                active.bluetooth = Some(authority);
                active.workers.push(worker.clone());
                routes.push(firemage_egress_proxy::BrokerRoute::new(
                    endpoints
                        .bluetooth
                        .context("Bluetooth endpoint is not reserved")?,
                    generation,
                    run.clone(),
                    Arc::new(Relay {
                        vm: vm.id.clone(),
                        run: run.clone(),
                        generation,
                        worker,
                        counts: counts.clone(),
                        host_permits: self.hardware.permits.clone(),
                    }),
                )?);
            }
            let _ports_guard = self.host.lock(&format!("broker-ports:{}", vm.id)).await;
            let ports = self
                .host
                .egress()
                .await?
                .replace_broker_group(
                    &vm.id,
                    identity.clone(),
                    firemage_egress_proxy::BrokerGroup::Hardware,
                    routes,
                )
                .await?;
            firemage_network::replace_broker_ports(&vm.id, ports).await?;
            anyhow::Ok(())
        }
        .await;
        if let Err(error) = result {
            tracing::debug!(vm = %vm.id, generation, error = %format_args!("{error:#}"), "hardware generation start failed");
            let _ = self.stop_hardware_generation(&vm.id, &mut active).await;
            return Err(error);
        }
        Ok(active)
    }
}

use super::HardwareActor;
use crate::HardwareBroker;
use anyhow::Context;
use firemage_wire::{
    HardwareEndpoints, HardwareGrants, HardwareIdentity, HardwareLifetime, HardwareUpdate,
    NetworkSpec, VmHardware, VmSpec,
};
use tracing::Instrument;

impl HardwareBroker<'_> {
    pub async fn update_hardware(
        &self,
        actor: &HardwareActor,
        id: &str,
        input: HardwareUpdate,
    ) -> anyhow::Result<VmHardware> {
        input.desired.ensure_valid()?;
        self.hardware_vm_row(actor, id).await?;
        let span = firemage_vm_log_layer::vm_span!(id, Hardware);
        let (host, hardware) = (self.host.owned(), self.hardware.clone());
        let (actor, id) = (actor.clone(), id.to_owned());
        let grants = input.desired.grants.len();
        firemage_runtime_host::spawn_operation(
            async move {
                let runtime = HardwareBroker::new(&*host, &hardware);
                let result = runtime.update_hardware_inner(&actor, &id, input).await;
                match &result {
                    Ok(_) => tracing::info!(grants, "hardware grants updated"),
                    Err(error) => tracing::warn!(
                        grants,
                        error = %format_args!("{error:#}"),
                        "hardware grant update refused"
                    ),
                }
                result
            }
            .instrument(span),
        )
        .await?
    }

    async fn update_hardware_inner(
        &self,
        actor: &HardwareActor,
        id: &str,
        input: HardwareUpdate,
    ) -> anyhow::Result<VmHardware> {
        let _egress = self.host.lock("egress-catalog").await;
        let _catalog = self.host.lock("hardware-catalog").await;
        let _vm = self.host.lock(id).await;
        let admin = self.is_hardware_administrator(actor).await?;
        let vm = self.hardware_vm_row(actor, id).await?;
        self.host.ensure_no_pending_update(id)?;
        let spec: VmSpec = serde_json::from_str(&vm.spec)?;
        let previous = self.current_hardware_owner(&vm).await?;
        let old: HardwareGrants = previous
            .as_ref()
            .map(|row| serde_json::from_str(&row.desired))
            .transpose()?
            .unwrap_or_default();
        if !admin {
            input.desired.ensure_withdrawal_from(&old)?;
        }
        let revision = previous.as_ref().map_or(0, |row| row.revision);
        if u64::try_from(revision)? != input.revision {
            return Err(firemage_queries::CatalogRevisionConflict.into());
        }
        let expanding = input.desired.grants.iter().any(|grant| {
            !old.grants.iter().any(|old| {
                old.id == grant.id
                    && old.device == grant.device
                    && grant.access.is_no_broader_than(old.access)
            })
        });
        let expanding_services = input.desired.grants.iter().any(|grant| {
            grant.access.is_network_service() && !old.grants.iter().any(|old| old == grant)
        });
        if expanding {
            firemage_errors::ensure_state!(
                spec.socket.is_none()
                    && spec.security.mode != firemage_wire::IsolationMode::External,
                "hardware requires a managed VM"
            );
        }
        if expanding_services {
            firemage_errors::ensure_state!(
                spec.network.is_some(),
                "host-service hardware requires a managed network interface"
            );
        }
        if input.desired.grants.iter().any(|grant| {
            grant.access == firemage_wire::HardwareAccess::RawUsb
                && !old.grants.iter().any(|old| old == grant)
        }) {
            firemage_errors::ensure_state!(
                spec.is_provisioned(),
                "Raw USB requires the guest agent. Enable Guest agent in the VM configuration before granting access; a running VM must be restarted."
            );
        }
        let observations = if expanding {
            self.hardware_observations().await?
        } else {
            Vec::new()
        };
        for grant in &input.desired.grants {
            let row = firemage_queries::hardware_device(
                self.host.db(),
                if admin { None } else { Some(&vm.owner_id) },
                &grant.device.to_string(),
            )
            .await?;
            let identity: HardwareIdentity = serde_json::from_str(&row.identity)?;
            let lifetime: HardwareLifetime = serde_json::from_str(&row.lifetime)?;
            firemage_errors::ensure_valid!(
                identity.method() == grant.access.method(),
                "hardware access profile does not match device"
            );
            let introduced = !old.grants.iter().any(|old| {
                old.id == grant.id
                    && old.device == grant.device
                    && grant.access.is_no_broader_than(old.access)
            });
            if introduced && grant.access == firemage_wire::HardwareAccess::RawUsb {
                firemage_errors::ensure_state!(
                    self.is_raw_usb_enabled(),
                    "raw USB is disabled in host configuration"
                );
                if vm.state == "running" {
                    let capability = self.raw_guest_capability(&vm, &spec).await;
                    firemage_errors::ensure_state!(
                        capability.state == firemage_wire::HardwareState::Present,
                        "{}",
                        capability
                            .reason
                            .as_deref()
                            .unwrap_or("guest raw USB support is unavailable")
                    );
                }
            }
            if introduced {
                firemage_errors::ensure_state!(
                    self.host.config().hardware.is_some(),
                    "hardware is disabled in host configuration"
                );
                firemage_errors::ensure_permitted!(
                    admin,
                    "administrator authority is required to grant hardware"
                );
                firemage_errors::ensure_state!(
                    observations
                        .iter()
                        .any(|observation| super::raw::is_observation_match(
                            &identity,
                            observation
                        ) && (observation.lifetime == lifetime
                            || matches!(
                                identity,
                                HardwareIdentity::RawUsb {
                                    observation: Some(_),
                                    ..
                                }
                            ))
                            && (lifetime == HardwareLifetime::Durable
                                || observation.id.to_string() == row.observation)),
                    "device observation is unavailable; refresh before granting access"
                );
            }
        }
        let endpoints = previous
            .as_ref()
            .map(|row| serde_json::from_str::<HardwareEndpoints>(&row.endpoints))
            .transpose()?
            .unwrap_or_default();
        let endpoints = self
            .reserve_hardware_endpoints(endpoints, &input.desired)
            .await?;
        if expanding_services {
            let policy = self.host.configured_egress(&vm.owner_id, &spec).await?;
            let ports = policy
                .as_ref()
                .map(|policy| policy.ports())
                .unwrap_or_default();
            firemage_errors::ensure_state!(
                endpoints.ports().all(|port| !ports.contains(&port)),
                "hardware endpoint conflicts with egress policy"
            );
        }
        if vm.state == "running" && expanding_services {
            let attachment = spec
                .network
                .as_ref()
                .context("hardware requires a managed network")?;
            let network: NetworkSpec = serde_json::from_str(
                &firemage_queries::network(self.host.db(), &vm.owner_id, &attachment.network)
                    .await?
                    .spec,
            )?;
            self.host
                .egress()
                .await?
                .preflight_brokers(
                    id,
                    &network.identity(attachment)?,
                    &endpoints.ports().collect::<Vec<_>>(),
                )
                .await?;
        }
        firemage_queries::update_vm_hardware(
            self.host.db(),
            &vm.owner_id,
            id,
            &input,
            &endpoints,
            admin,
        )
        .await?;
        self.clear_raw_failures(id);
        self.reconcile_hardware_vm(&vm).await;
        self.refresh_guest_environment(&vm, true).await;
        self.hardware_vm_view(&vm).await
    }
}

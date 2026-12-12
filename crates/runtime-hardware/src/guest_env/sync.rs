use super::deliveries::{Identity, Overlay};
use crate::HardwareBroker;
use firemage_guest_control_protocol::{Command, Request, VERSION};
use firemage_orm::{vm_hardware, vms};
use firemage_wire::{HardwareEndpoints, HardwareGrants, VmSpec};
use std::time::{Duration, Instant};
use tracing::Instrument;

const PUSH_TIMEOUT: Duration = Duration::from_secs(2);

/// Variables for `spec`'s guest from its hardware row: values of granted service methods and
/// `None` for reserved methods without a grant. Names the spec sets itself are left alone.
pub(crate) fn overlay(
    spec: &VmSpec,
    hardware: Option<&vm_hardware::Model>,
) -> anyhow::Result<Overlay> {
    let Some(row) = hardware.filter(|_| spec.network.is_some() && spec.socket.is_none()) else {
        return Ok(Overlay::new());
    };
    let endpoints: HardwareEndpoints = serde_json::from_str(&row.endpoints)?;
    let grants: HardwareGrants = serde_json::from_str(&row.desired)?;
    let mut values = endpoints.granted_environment(&grants);
    values.retain(|name, _| !spec.environment.contains_key(name));
    Ok(values)
}

fn running_identity(vm: &vms::Model) -> Option<Identity> {
    (vm.state == "running")
        .then(|| vm.pid.zip(vm.process_start.clone()))
        .flatten()
}

impl HardwareBroker<'_> {
    pub async fn hardware_environment(
        &self,
        owner: &str,
        id: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<Overlay> {
        let row = firemage_queries::vm_hardware(self.host.db(), owner, id).await?;
        overlay(spec, row.as_ref())
    }

    /// Records the overlay a new seed carries until `prepare` ties it to the booting VMM.
    pub fn seed_guest_environment(&self, id: &str, values: Overlay) {
        self.hardware.deliveries().seed_boot(id, values);
    }

    pub async fn adopt_guest_environment(&self, owner: &str, id: &str) {
        if let Ok(vm) = firemage_queries::vm(self.host.db(), owner, id).await
            && let Some(identity) = vm.pid.zip(vm.process_start)
        {
            self.hardware.deliveries().adopt_boot(id, &identity);
        }
    }

    pub(crate) fn forget_guest_environment(&self, id: &str) {
        self.hardware.deliveries().forget(id);
    }

    /// Re-reads the hardware row and offers a push; `force` skips the failure backoff.
    pub(crate) async fn refresh_guest_environment(&self, vm: &vms::Model, force: bool) {
        if let Ok(row) = firemage_queries::vm_hardware(self.host.db(), &vm.owner_id, &vm.id).await {
            self.offer_guest_environment(vm, row.as_ref(), force);
        }
    }

    /// Starts a push when `vm`'s helper may hold a stale overlay. Never waits on the guest,
    /// so callers may hold catalog locks; at most one push per VM is in flight.
    pub(crate) fn offer_guest_environment(
        &self,
        vm: &vms::Model,
        hardware: Option<&vm_hardware::Model>,
        force: bool,
    ) {
        let Some(identity) = running_identity(vm) else {
            return;
        };
        let Ok(spec) = serde_json::from_str::<VmSpec>(&vm.spec) else {
            return;
        };
        let Ok(desired) = overlay(&spec, hardware) else {
            return;
        };
        let mut deliveries = self.hardware.deliveries();
        if !deliveries.is_push_due(&vm.id, &identity, &desired, Instant::now(), force) {
            return;
        }
        if !deliveries.running.insert(vm.id.clone()) {
            if force {
                deliveries.rerun.insert(vm.id.clone());
            }
            return;
        }
        drop(deliveries);
        let (host, hardware) = (self.host.owned(), self.hardware.clone());
        let (owner, id) = (vm.owner_id.clone(), vm.id.clone());
        let span = firemage_vm_log_layer::vm_span!(id, Hardware);
        firemage_runtime_host::spawn_operation(
            async move {
                let runtime = HardwareBroker::new(&*host, &hardware);
                let mut force = force;
                loop {
                    runtime.sync_guest_environment(&owner, &id, force).await;
                    let mut deliveries = runtime.hardware.deliveries();
                    if !deliveries.rerun.remove(&id) {
                        deliveries.running.remove(&id);
                        break;
                    }
                    force = true;
                }
            }
            .instrument(span),
        );
    }

    // Pushes the current overlay to the running helper; failures never touch hardware state.
    async fn sync_guest_environment(&self, owner: &str, id: &str, force: bool) {
        let (Ok(vm), Ok(hardware)) = (
            firemage_queries::vm(self.host.db(), owner, id).await,
            firemage_queries::vm_hardware(self.host.db(), owner, id).await,
        ) else {
            return;
        };
        let Some(identity) = running_identity(&vm) else {
            return;
        };
        let Ok(spec) = serde_json::from_str::<VmSpec>(&vm.spec) else {
            return;
        };
        let Ok(desired) = overlay(&spec, hardware.as_ref()) else {
            return;
        };
        if !self
            .hardware
            .deliveries()
            .is_push_due(id, &identity, &desired, Instant::now(), force)
        {
            return;
        }
        // Without managed control nothing in the guest can take the overlay.
        let result = if self.host.is_managed_control_boot(&vm) {
            let request = Request {
                version: VERSION,
                request_id: uuid::Uuid::new_v4().to_string(),
                expected_generation: 0,
                generation: 0,
                command: Command::HardwareEnvironment {
                    values: desired.clone(),
                },
            };
            tokio::time::timeout(
                PUSH_TIMEOUT,
                self.host.guest_control_response(&vm, &spec, &request),
            )
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("guest control timed out")))
            .map(drop)
        } else {
            Ok(())
        };
        let mut deliveries = self.hardware.deliveries();
        match result {
            Ok(()) => {
                tracing::debug!(
                    vm = id,
                    values = desired.len(),
                    "guest hardware environment delivered"
                );
                deliveries.delivered(id, &identity, desired)
            }
            Err(error) => {
                if deliveries.failed(id, &identity, Instant::now()) {
                    tracing::warn!(vm = id, %error, "guest hardware environment not delivered; retrying with backoff");
                }
            }
        }
    }
}

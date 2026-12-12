use crate::HardwareBroker;
use firemage_guest_control_protocol::Command;
use firemage_orm::vms::Model;
use firemage_wire::{HardwareCapability, HardwareMethod, HardwareState, VmSpec};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::OnceCell;

const MAX_CACHED_BOOTS: usize = 256;
const CACHE_TTL: Duration = Duration::from_secs(30);
const STARTUP_RETRY: Duration = Duration::from_secs(5);

pub(super) struct CachedCapability {
    capability: HardwareCapability,
    expires: Instant,
}

impl CachedCapability {
    fn confirmed(capability: HardwareCapability) -> Self {
        Self {
            capability,
            expires: Instant::now() + CACHE_TTL,
        }
    }

    fn retry(reason: &str) -> Self {
        Self {
            capability: unavailable(reason),
            expires: Instant::now() + STARTUP_RETRY,
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct GuestUsb {
    entries: Arc<Mutex<BTreeMap<String, Entry>>>,
}

struct Entry {
    pid: Option<i32>,
    start: Option<String>,
    created: Instant,
    value: Arc<OnceCell<CachedCapability>>,
}

impl Entry {
    fn is_fresh(&self, now: Instant) -> bool {
        self.value.get().map_or_else(
            || now.duration_since(self.created) < CACHE_TTL,
            |value| now < value.expires,
        )
    }
}

impl GuestUsb {
    pub(super) fn cell(&self, row: &Model) -> Option<Arc<OnceCell<CachedCapability>>> {
        let mut entries = self.entries.lock().ok()?;
        let now = Instant::now();
        entries.retain(|_, entry| entry.is_fresh(now));
        if let Some(entry) = entries.get(&row.id)
            && entry.pid == row.pid
            && entry.start == row.process_start
        {
            return Some(entry.value.clone());
        }
        if entries.len() >= MAX_CACHED_BOOTS
            && let Some(id) = entries
                .iter()
                .min_by_key(|(_, entry)| entry.created)
                .map(|(id, _)| id.clone())
        {
            entries.remove(&id);
        }
        let value = Arc::new(OnceCell::new());
        entries.insert(
            row.id.clone(),
            Entry {
                pid: row.pid,
                start: row.process_start.clone(),
                created: Instant::now(),
                value: value.clone(),
            },
        );
        Some(value)
    }
}

impl HardwareBroker<'_> {
    /// Capability is an advisory cache keyed by the actual VMM boot, never host authorization.
    pub(crate) async fn raw_guest_capability(
        &self,
        row: &Model,
        spec: &VmSpec,
    ) -> HardwareCapability {
        let reason = match row.state.as_str() {
            "defined" | "stopped" | "failed" => Some(
                "Applies on next start with a compatible guest helper, VHCI kernel and device driver.",
            ),
            "paused" => Some("Resume the VM before checking or attaching raw USB."),
            "ready" | "running" => None,
            _ => Some("Wait for the VM's current operation to finish."),
        };
        if let Some(reason) = reason {
            return unavailable(reason);
        }
        if !self.host.is_managed_control_boot(row) {
            return unavailable(
                "This boot has no guest agent. Enable Guest agent in the VM configuration and restart. Custom disks must include a compatible helper and init.",
            );
        }
        let Some(cell) = self.hardware.raw_guest.cell(row) else {
            return unavailable("The guest USB capability cache is unavailable.");
        };
        let pending = cell.get_or_init(|| async {
            // A cold helper must recover promptly; concurrent callers still share one bounded probe.
            tokio::time::timeout(Duration::from_millis(1500), self.probe_raw_guest(row, spec)).await
                .unwrap_or_else(|_| CachedCapability::retry("The guest helper did not answer the raw USB check. Retry after the guest is ready."))
        });
        tokio::time::timeout(Duration::from_secs(2), pending)
            .await
            .map(|value| value.capability.clone())
            .unwrap_or_else(|_| unavailable("The guest raw USB check is still pending."))
    }

    async fn probe_raw_guest(&self, row: &Model, spec: &VmSpec) -> CachedCapability {
        let outer = match self.host.guest_control_status(row, spec).await {
            Ok(status) => status.generation,
            Err(_) => {
                return CachedCapability::retry(
                    "The guest helper is unavailable. Verify guest startup and vsock support.",
                );
            }
        };
        let capability = match self
            .raw_usb_command(row, spec, outer, Command::UsbCapabilities)
            .await
        {
            Ok(status) if status.available => HardwareCapability {
                method: HardwareMethod::RawUsb,
                state: HardwareState::Present,
                reason: None,
                host: None,
            },
            Ok(status) => unavailable(&format!(
                "{} Select a compatible guest kernel and helper; a VM restart is required.",
                status
                    .reason
                    .as_deref()
                    .unwrap_or("Guest VHCI is unavailable.")
            )),
            Err(_) => {
                return CachedCapability::retry(
                    "The guest helper could not report raw USB support. Verify guest startup, helper and kernel compatibility.",
                );
            }
        };
        CachedCapability::confirmed(capability)
    }
}

#[cfg(test)]
mod tests;

fn unavailable(reason: &str) -> HardwareCapability {
    HardwareCapability {
        method: HardwareMethod::RawUsb,
        state: HardwareState::Unavailable,
        reason: Some(reason.into()),
        host: None,
    }
}

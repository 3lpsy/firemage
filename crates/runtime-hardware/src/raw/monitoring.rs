use super::state::Active;
use crate::{HardwareBroker, state::Counts};
use firemage_hardware_worker::RawUsbWorkerStatus;
use firemage_wire::{
    HardwareEvent, HardwareMethod, HardwareOperation, HardwareVerdict, RawUsbTransfers,
};
use std::sync::{Arc, atomic::Ordering};

pub(super) struct RawCounts {
    vm: Arc<Counts>,
    device: Arc<Counts>,
}

impl Drop for RawCounts {
    fn drop(&mut self) {
        self.vm.active.fetch_sub(1, Ordering::Relaxed);
        self.device.active.fetch_sub(1, Ordering::Relaxed);
    }
}

impl HardwareBroker<'_> {
    pub(super) async fn raw_opened(&self, active: &mut Active) -> anyhow::Result<()> {
        let vm = self
            .hardware
            .counts
            .lock()
            .await
            .entry(active.vm.id.clone())
            .or_default()
            .clone();
        let device = self
            .hardware
            .device_counts
            .lock()
            .map_err(|_| anyhow::anyhow!("hardware device counters unavailable"))?
            .entry((active.vm.id.clone(), active.grant.device))
            .or_default()
            .clone();
        vm.active.fetch_add(1, Ordering::Relaxed);
        device.active.fetch_add(1, Ordering::Relaxed);
        // No await separates increments from the owning guard, so cancellation cannot leak counts.
        active.counts = Some(RawCounts { vm, device });
        self.hardware
            .raw
            .failures
            .lock()
            .map_err(|_| anyhow::anyhow!("raw USB failures unavailable"))?
            .remove(&(active.vm.id.clone(), active.grant.id));
        let first = self
            .hardware
            .raw
            .seen
            .lock()
            .map_err(|_| anyhow::anyhow!("raw USB history unavailable"))?
            .insert((active.vm.id.clone(), active.grant.id));
        self.raw_event(
            active,
            if first {
                HardwareOperation::Attach
            } else {
                HardwareOperation::Reconnect
            },
            HardwareVerdict::Allowed,
            0,
            0,
            Default::default(),
        )
        .await;
        Ok(())
    }

    pub(super) async fn raw_closed(&self, active: &mut Active) {
        if active.counts.take().is_none() {
            return;
        }
        self.raw_event(
            active,
            HardwareOperation::Detach,
            HardwareVerdict::Revoked,
            0,
            0,
            Default::default(),
        )
        .await;
    }

    pub(super) async fn sample_raw_usb(&self, active: &mut Active, status: &RawUsbWorkerStatus) {
        let up = status
            .counters
            .bytes_to_host
            .saturating_sub(active.counters.bytes_to_host);
        let down = status
            .counters
            .bytes_to_guest
            .saturating_sub(active.counters.bytes_to_guest);
        let transfers = RawUsbTransfers {
            submitted: status
                .counters
                .submitted_transfers
                .saturating_sub(active.counters.submitted_transfers),
            completed: status
                .counters
                .completed_transfers
                .saturating_sub(active.counters.completed_transfers),
            errors: status
                .counters
                .transfer_errors
                .saturating_sub(active.counters.transfer_errors),
            stream_errors: status
                .counters
                .errors
                .saturating_sub(active.counters.errors),
        };
        active.counters = status.counters;
        if let Some(counts) = &active.counts {
            for counts in [&counts.vm, &counts.device] {
                counts.up.fetch_add(up, Ordering::Relaxed);
                counts.down.fetch_add(down, Ordering::Relaxed);
            }
        }
        if up != 0 || down != 0 || transfers != RawUsbTransfers::default() {
            self.raw_event(
                active,
                HardwareOperation::Transfer,
                if transfers.errors == 0 && transfers.stream_errors == 0 {
                    HardwareVerdict::Allowed
                } else {
                    HardwareVerdict::Failed
                },
                up,
                down,
                transfers,
            )
            .await;
        }
        active.sampled_at_ms = chrono::Utc::now().timestamp_millis();
    }

    pub(super) async fn raw_event(
        &self,
        active: &Active,
        operation: HardwareOperation,
        verdict: HardwareVerdict,
        up: u64,
        down: u64,
        transfers: RawUsbTransfers,
    ) {
        if !active.recording {
            return;
        }
        let Ok(vm) = active.vm.id.parse() else {
            return;
        };
        let now = chrono::Utc::now().timestamp_millis();
        let start = if operation == HardwareOperation::Transfer {
            active.sampled_at_ms.min(now)
        } else {
            now
        };
        let event = HardwareEvent {
            id: uuid::Uuid::new_v4(),
            vm_id: vm,
            run_id: active.row.run_id.as_ref().and_then(|id| id.parse().ok()),
            device_id: Some(active.grant.device),
            generation: active.generation,
            method: HardwareMethod::RawUsb,
            operation,
            port: None,
            verdict,
            started_at_ms: start,
            duration_ms: (now - start) as u64,
            bytes_up: up,
            bytes_down: down,
            raw_usb: Some(transfers),
        };
        let _ = firemage_queries::write_hardware_event(self.host.db(), &active.vm.owner_id, &event)
            .await;
    }
}

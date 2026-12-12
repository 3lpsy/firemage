use crate::HardwareBroker;
use firemage_wire::{
    HardwareEvent, HardwareGrant, HardwareOperation, HardwareState, HardwareVerdict,
};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub(super) struct Failure {
    pub device: Uuid,
    pub reason: String,
    pub at: Instant,
}

pub(crate) fn diagnostic(error: &anyhow::Error) -> String {
    error
        .to_string()
        .chars()
        .filter(|c| !c.is_control())
        .scan(0, |size, c| {
            *size += c.len_utf8();
            (*size <= 256).then_some(c)
        })
        .collect()
}

impl HardwareBroker<'_> {
    pub(crate) fn forget_raw_feedback(&self, vm: &str) {
        self.clear_raw_failures(vm);
        if let Ok(mut seen) = self.hardware.raw.seen.lock() {
            seen.retain(|(id, _)| id != vm);
        }
    }

    pub(crate) fn clear_raw_failures(&self, vm: &str) {
        if let Ok(mut failures) = self.hardware.raw.failures.lock() {
            failures.retain(|(id, _), _| id != vm);
        }
    }

    pub(super) fn raw_retry_wait(&self, vm: &str, grant: Uuid) -> Option<String> {
        let Ok(failures) = self.hardware.raw.failures.lock() else {
            return Some("USB retry state unavailable".into());
        };
        failures
            .get(&(vm.into(), grant))
            .filter(|failure| failure.at.elapsed() < Duration::from_secs(5))
            .map(|failure| failure.reason.clone())
    }

    pub(super) async fn raw_failed(
        &self,
        vm: &firemage_orm::vms::Model,
        grant: &HardwareGrant,
        error: &anyhow::Error,
        recording: bool,
    ) {
        let reason = diagnostic(error);
        if let Ok(mut failures) = self.hardware.raw.failures.lock() {
            if failures.len() >= 1024
                && let Some(oldest) = failures
                    .iter()
                    .min_by_key(|(_, failure)| failure.at)
                    .map(|(id, _)| id.clone())
            {
                failures.remove(&oldest);
            }
            failures.insert(
                (vm.id.clone(), grant.id),
                Failure {
                    device: grant.device,
                    reason,
                    at: Instant::now(),
                },
            );
        }
        if !recording {
            return;
        }
        let Ok(Some(row)) =
            firemage_queries::vm_hardware(self.host.db(), &vm.owner_id, &vm.id).await
        else {
            return;
        };
        let Ok(vm_id) = vm.id.parse() else {
            return;
        };
        let event = HardwareEvent {
            id: Uuid::new_v4(),
            vm_id,
            run_id: firemage_queries::active_run(self.host.db(), &vm.owner_id, &vm.id)
                .await
                .ok()
                .flatten()
                .and_then(|row| row.id.parse().ok()),
            device_id: Some(grant.device),
            generation: row.generation.max(1) as u64,
            method: firemage_wire::HardwareMethod::RawUsb,
            operation: HardwareOperation::Attach,
            port: None,
            verdict: HardwareVerdict::Failed,
            started_at_ms: chrono::Utc::now().timestamp_millis(),
            duration_ms: 0,
            bytes_up: 0,
            bytes_down: 0,
            raw_usb: Some(Default::default()),
        };
        let _ = firemage_queries::write_hardware_event(self.host.db(), &vm.owner_id, &event).await;
    }

    pub(crate) async fn raw_device_status(
        &self,
        vm: Option<&str>,
        device: Uuid,
    ) -> Option<(HardwareState, String)> {
        let active = self.hardware.raw.active.lock().await;
        if active
            .values()
            .any(|active| active.grant.device == device && vm == Some(active.vm.id.as_str()))
        {
            return None;
        }
        if active.values().any(|active| active.grant.device == device) {
            return Some((
                HardwareState::Busy,
                "Device is attached by another raw USB lease.".into(),
            ));
        }
        drop(active);
        if let Ok(rows) = firemage_queries::usb_leases(self.host.db()).await
            && let Some(row) = rows
                .into_iter()
                .find(|row| row.device_id == device.to_string())
        {
            return Some({
                if row.stage == "recovery-pending" {
                    (
                        HardwareState::Unavailable,
                        row.error
                            .unwrap_or_else(|| "Host driver recovery is pending.".into()),
                    )
                } else {
                    (
                        HardwareState::Busy,
                        "Device has a host USB lease pending recovery.".into(),
                    )
                }
            });
        }
        let Ok(failures) = self.hardware.raw.failures.lock() else {
            return Some((
                HardwareState::Unavailable,
                "USB retry state unavailable".into(),
            ));
        };
        let failure = failures
            .iter()
            .find(|((id, _), failure)| failure.device == device && vm.is_none_or(|vm| id == vm))
            .map(|(_, failure)| failure.reason.clone());
        if let Some(reason) = failure {
            return Some((HardwareState::Unavailable, reason));
        }
        None
    }
}

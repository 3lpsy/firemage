use std::{future::Future, pin::Pin};

use anyhow::{Result, ensure};
use firemage_usbip_protocol::LayoutObservation;
use serde::{Deserialize, Serialize};

pub struct RawUsbWorkerConfig {
    pub uid: u32,
    pub gid: u32,
    pub generation: u64,
    pub devid: u32,
    pub descriptors: Vec<u8>,
    pub observed: LayoutObservation,
    pub cgroup_procs: Option<std::sync::Arc<std::fs::File>>,
}

/// Bound by the caller to one immutable device lease; workers cannot select a device or path.
pub trait RawUsbObserver: Send + Sync {
    fn observe(&self) -> Pin<Box<dyn Future<Output = Result<LayoutObservation>> + Send + '_>>;
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RawUsbCounters {
    pub bytes_to_host: u64,
    pub bytes_to_guest: u64,
    pub guest_frames: u64,
    pub host_frames: u64,
    pub submitted_transfers: u64,
    pub completed_transfers: u64,
    pub transfer_errors: u64,
    pub errors: u64,
}

impl RawUsbCounters {
    // Shared worker memory is untrusted telemetry; old or torn snapshots cannot lower host totals.
    pub(super) fn merge(&mut self, other: &Self) {
        self.bytes_to_host = self.bytes_to_host.max(other.bytes_to_host);
        self.bytes_to_guest = self.bytes_to_guest.max(other.bytes_to_guest);
        self.guest_frames = self.guest_frames.max(other.guest_frames);
        self.host_frames = self.host_frames.max(other.host_frames);
        self.submitted_transfers = self.submitted_transfers.max(other.submitted_transfers);
        self.completed_transfers = self.completed_transfers.max(other.completed_transfers);
        self.transfer_errors = self.transfer_errors.max(other.transfer_errors);
        self.errors = self.errors.max(other.errors);
    }

    // Called only after a complete response validates; late and cancelled completions are excluded.
    pub(super) fn complete(&mut self, frame: &[u8]) -> anyhow::Result<()> {
        let header = frame
            .first_chunk::<48>()
            .ok_or_else(|| anyhow::anyhow!("truncated USB completion header"))?;
        let words = header.as_chunks::<4>().0;
        if words[0] != 3u32.to_be_bytes() {
            return Ok(());
        }
        let packets = u32::from_be_bytes(words[8]) as usize;
        anyhow::ensure!(
            packets <= (frame.len() - header.len()) / 16,
            "truncated USB completion descriptors"
        );
        self.completed_transfers = self.completed_transfers.saturating_add(1);
        let packet_errors = frame[frame.len() - packets * 16..]
            .as_chunks::<16>()
            .0
            .iter()
            .any(|packet| packet[12..16] != 0i32.to_be_bytes());
        if words[5] != 0i32.to_be_bytes() || packet_errors {
            self.transfer_errors = self.transfer_errors.saturating_add(1);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RawUsbPhase {
    Running,
    Closed,
    Failed,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RawUsbWorkerStatus {
    pub phase: RawUsbPhase,
    pub counters: RawUsbCounters,
    pub reason: Option<String>,
}

impl Default for RawUsbWorkerStatus {
    fn default() -> Self {
        Self {
            phase: RawUsbPhase::Running,
            counters: RawUsbCounters::default(),
            reason: None,
        }
    }
}

impl RawUsbWorkerStatus {
    pub(super) fn ensure_valid(&self) -> Result<()> {
        ensure!(
            self.reason
                .as_ref()
                .is_none_or(|reason| reason.len() <= 256 && !reason.chars().any(char::is_control)),
            "invalid raw USB diagnostic"
        );
        ensure!(
            self.phase != RawUsbPhase::Running || self.reason.is_none(),
            "running raw USB worker has failure reason"
        );
        Ok(())
    }

    pub(super) fn fail(&mut self, reason: &str) {
        self.counters.errors = self.counters.errors.saturating_add(1);
        self.phase = RawUsbPhase::Failed;
        self.reason = Some(
            reason
                .chars()
                .filter(|character| !character.is_control())
                .scan(0, |size, character| {
                    *size += character.len_utf8();
                    (*size <= 256).then_some(character)
                })
                .collect(),
        );
    }
}

use firemage_guest_control_protocol::MountRunBinding;
use firemage_mount_types::{MountRunPhase, MountStatusAvailability, VmMountStatus};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub(super) version: u32,
    pub(super) kernel_boot: String,
    pub(super) boot_bindings: Vec<MountRunBinding>,
    pub(super) progress: VmMountStatus,
    pub(super) released: bool,
    pub(super) freeze_owner: Option<String>,
    pub(super) last_thaw: Option<String>,
    pub(super) resume_ready: BTreeMap<String, u64>,
    pub(super) outbound: BTreeMap<String, u64>,
}

impl Record {
    pub(super) fn run_token(&self) -> io::Result<&str> {
        self.progress
            .run_token
            .as_deref()
            .ok_or_else(|| io::Error::other("missing mount run token"))
    }
    pub(super) fn ensure_valid(&self) -> io::Result<()> {
        if self.version != 2 || !firemage_mount_types::is_sync_token(&self.kernel_boot) {
            return Err(io::Error::other("invalid guest mount run record"));
        }
        firemage_guest_control_protocol::ensure_mount_run_bindings(&self.boot_bindings)?;
        self.progress.ensure_valid().map_err(io::Error::other)?;
        if self.progress.availability != MountStatusAvailability::Current
            || self.progress.phase == MountRunPhase::Unavailable
            || (self.progress.phase == MountRunPhase::Suspended) != self.freeze_owner.is_some()
            || self
                .freeze_owner
                .as_deref()
                .is_some_and(|id| !firemage_mount_types::is_sync_token(id))
            || self
                .last_thaw
                .as_deref()
                .is_some_and(|id| !firemage_mount_types::is_sync_token(id))
            || (!self.released && self.progress.phase == MountRunPhase::Active)
            || self.resume_ready.iter().any(|(id, generation)| {
                !self.progress.mounts.iter().any(|mount| {
                    &mount.mount_id == id && mount.binding_generation == Some(*generation)
                })
            })
            || self.outbound.iter().any(|(id, generation)| {
                !self.progress.mounts.iter().any(|mount| {
                    &mount.mount_id == id && mount.binding_generation == Some(*generation)
                })
            })
        {
            return Err(io::Error::other("inconsistent guest mount run record"));
        }
        Ok(())
    }
}

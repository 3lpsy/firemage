use super::VmSpec;
use crate::VmKind;
use firemage_guest_protocol::{GuestVolume, is_within};
use serde::{Deserialize, Serialize};

pub use firemage_guest_protocol::MAX_VOLUMES;
pub const VOLUME_MIN_MIB: u64 = 64;
/// Hard limit per volume: 2 TiB.
pub const VOLUME_MAX_MIB: u64 = 2 * 1024 * 1024;

/// A VM-private ext4 disk that outlives root disk rebuilds. Persistent managed VMs only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Volume {
    pub name: String,
    pub size_mib: u64,
    pub guest_path: String,
}

impl Volume {
    /// Firecracker drive id; volume names have no `-`, so ids stay in Firecracker's charset.
    pub fn drive_id(&self) -> String {
        format!("volume_{}", self.name)
    }
    /// Disk file in the VM directory and the jail.
    pub fn file_name(&self) -> String {
        volume_file(&self.name)
    }
    pub fn guest(&self) -> GuestVolume {
        GuestVolume {
            name: self.name.clone(),
            guest_path: self.guest_path.clone(),
        }
    }
    /// Name, guest path and size rules of one volume.
    pub fn validate(&self) -> anyhow::Result<()> {
        self.guest().validate()?;
        firemage_errors::ensure_valid!(
            (VOLUME_MIN_MIB..=VOLUME_MAX_MIB).contains(&self.size_mib),
            "volume {} size_mib must be {VOLUME_MIN_MIB}-{VOLUME_MAX_MIB}",
            self.name
        );
        Ok(())
    }
}

/// List rules (count, unique names, no nested paths) and each volume's own rules. The VM form
/// applies the same function.
pub fn validate_volumes(volumes: &[Volume]) -> anyhow::Result<()> {
    let guests = volumes.iter().map(Volume::guest).collect::<Vec<_>>();
    firemage_guest_protocol::validate_volumes(&guests)?;
    volumes.iter().try_for_each(Volume::validate)
}

/// A declared volume and its host disk, from `GET /v1/vms/{id}/volumes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeView {
    pub name: String,
    pub guest_path: String,
    pub size_mib: u64,
    /// `None` until the next start creates the disk.
    pub disk: Option<VolumeDisk>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeDisk {
    pub capacity_bytes: u64,
    /// Host allocation (`st_blocks * 512`); grows as the guest writes, filesystem metadata included.
    pub allocated_bytes: u64,
}

/// Disk file of volume `name`; callers validate the name before joining it to a path.
pub fn volume_file(name: &str) -> String {
    format!("volume-{name}.ext4")
}

/// `^[a-z][a-z0-9_]{0,15}$`, excluding `rootfs` and `firemage*`.
pub fn ensure_volume_name(name: &str) -> anyhow::Result<()> {
    firemage_guest_protocol::validate_volume_name(name)
        .map_err(|error| firemage_errors::mark(firemage_errors::Kind::Invalid, error))
}

impl VmSpec {
    /// Volume rules that depend on the rest of the spec: VM kind, guest helper, drives and mounts.
    pub(super) fn validate_volume_placement(&self) -> anyhow::Result<()> {
        if self.volumes.is_empty() {
            return Ok(());
        }
        firemage_errors::ensure_valid!(
            self.kind() == VmKind::Persistent && self.socket.is_none(),
            "volumes require a Persistent managed VM"
        );
        validate_volumes(&self.volumes)?;
        for volume in &self.volumes {
            firemage_errors::ensure_valid!(
                self.drives
                    .iter()
                    .all(|drive| drive.id != volume.drive_id()),
                "drive id {} is reserved for volume {}",
                volume.drive_id(),
                volume.name
            );
            firemage_errors::ensure_valid!(
                self.mounts
                    .iter()
                    .all(|mount| !is_within(&volume.guest_path, &mount.guest_path)),
                "volume {} cannot be at or under a synchronized mount",
                volume.name
            );
        }
        Ok(())
    }
}

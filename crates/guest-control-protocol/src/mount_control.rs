use crate::Binding;
use firemage_mount_types::{
    AttachmentDefinition, MAX_MOUNT_STATUS_BINDINGS, MountStartup, is_sync_token,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, io};

pub const MOUNT_CONTROL_VERSION: u32 = 2;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountCapabilities {
    pub version: u32,
    pub mount_protocol_version: u32,
    pub startup_progress: bool,
    #[serde(default)]
    pub read_only_views: bool,
}

impl MountCapabilities {
    pub fn current() -> Self {
        Self {
            version: MOUNT_CONTROL_VERSION,
            mount_protocol_version: 4,
            startup_progress: true,
            read_only_views: true,
        }
    }
    pub fn ensure_valid(&self) -> io::Result<()> {
        if self.version != MOUNT_CONTROL_VERSION
            || self.mount_protocol_version != 4
            || !self.startup_progress
        {
            return Err(firemage_mount_types::mount_upgrade_required());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountRunBinding {
    pub mount_id: String,
    pub guest_path: String,
    pub generation: u64,
    pub startup: MountStartup,
}

impl From<&Binding> for MountRunBinding {
    fn from(binding: &Binding) -> Self {
        Self {
            mount_id: binding.config.attachment.mount_id.clone(),
            guest_path: binding.config.attachment.guest_path.clone(),
            generation: binding.generation,
            startup: binding.config.attachment.startup,
        }
    }
}

// A sorted, exact boot set keeps replay comparisons independent of catalog order.
pub fn ensure_mount_run_bindings(bindings: &[MountRunBinding]) -> io::Result<()> {
    if bindings.len() > MAX_MOUNT_STATUS_BINDINGS {
        return Err(io::Error::other("too many mount run bindings"));
    }
    let mut ids = BTreeSet::new();
    let mut previous: Option<&str> = None;
    let mut definitions = vec![];
    for binding in bindings {
        if binding.generation == 0
            || !ids.insert(&binding.mount_id)
            || previous.is_some_and(|previous| previous >= binding.mount_id.as_str())
        {
            return Err(io::Error::other(
                "invalid mount run binding identity or order",
            ));
        }
        previous = Some(&binding.mount_id);
        definitions.push(AttachmentDefinition {
            mount_id: binding.mount_id.clone(),
            guest_path: binding.guest_path.clone(),
            direction: Default::default(),
            read_only: false,
            permissions: Default::default(),
            startup: binding.startup,
        });
    }
    firemage_mount_types::ensure_guest_destinations(&definitions).map_err(io::Error::other)?;
    firemage_mount_types::ensure_mount_progress_capacity(&definitions).map_err(io::Error::other)
}

pub fn ensure_mount_run_token(token: &str) -> io::Result<()> {
    if !is_sync_token(token) {
        return Err(io::Error::other("invalid mount run token"));
    }
    Ok(())
}

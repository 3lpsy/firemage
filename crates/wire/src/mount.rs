pub use firemage_mount_types::{
    AttachmentDefinition, MountDefinition, MountSource, is_tree_identity,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CatalogMount {
    pub id: String,
    pub owner_id: String,
    pub revision: u64,
    #[serde(flatten)]
    pub definition: MountDefinition,
    pub attachments: Vec<MountVmReference>,
    pub grants: Vec<MountGrant>,
    pub can_write: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MountVmReference {
    pub vm_id: String,
    pub guest_path: String,
    pub direction: firemage_mount_types::Direction,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountUpdate {
    pub revision: u64,
    #[serde(flatten)]
    pub definition: MountDefinition,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountGrant {
    pub user_id: String,
    #[serde(default)]
    pub write: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountAttachments {
    pub mounts: Vec<AttachmentDefinition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_init: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<MountAttachmentState>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountAttachmentState {
    pub mounts: Vec<AttachmentDefinition>,
    #[serde(default)]
    pub mount_init: Option<crate::MountInit>,
}

pub fn validate_mount_attachments(mounts: &[AttachmentDefinition]) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(mounts.len() <= 32, "at most 32 mounts per VM");
    firemage_mount_types::ensure_guest_destinations(mounts)
        .map_err(|error| firemage_errors::invalid!("{error}"))?;
    for attachment in mounts {
        crate::ensure_asset_id(&attachment.mount_id)?;
    }
    firemage_mount_types::ensure_mount_progress_capacity(mounts)
        .map_err(|error| firemage_errors::invalid!("{error}"))?;
    Ok(())
}

pub use firemage_mount_types::Limits as MountLimits;
pub use firemage_mount_types::{
    DEFAULT_AUDIT_INTERVAL as DEFAULT_MOUNT_AUDIT_INTERVAL, audit_interval as mount_audit_interval,
};

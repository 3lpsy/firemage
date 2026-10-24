use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigMount {
    pub name: String,
    pub guest_path: String,
    #[serde(default)]
    pub direction: firemage_mount_types::Direction,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    #[serde(
        default,
        skip_serializing_if = "firemage_mount_types::MountStartup::is_background"
    )]
    pub startup: firemage_mount_types::MountStartup,
    #[serde(default)]
    pub permissions: firemage_mount_types::Permissions,
}
impl ConfigMount {
    pub fn resolve(&self, id: String) -> crate::AttachmentDefinition {
        crate::AttachmentDefinition {
            mount_id: id,
            guest_path: self.guest_path.clone(),
            direction: self.direction,
            read_only: self.read_only,
            startup: self.startup,
            permissions: self.permissions.clone(),
        }
    }
    pub fn validate(&self) -> anyhow::Result<()> {
        crate::ensure_name(&self.name)?;
        crate::validate_mount_attachments(&[
            self.resolve("00000000-0000-4000-8000-000000000001".into())
        ])
    }
}

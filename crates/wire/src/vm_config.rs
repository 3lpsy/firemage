use crate::{Asset, AssetAttachment, VmSpec};
use serde::{Deserialize, Serialize};

/// Portable catalog references use aliases; resolved credentials are never included.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VmConfigDocument {
    pub version: u32,
    pub kernel_alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub egress_policy_alias: Option<String>,
    #[serde(default)]
    pub attachments: Vec<ConfigAttachment>,
    pub vm: VmSpec,
}

impl VmConfigDocument {
    /// Portability gate: aliases instead of catalog ids, no attached socket, no catalog kernel
    /// as a disk. `allow_local` admits `Asset::Local` disks (manifests); exports refuse them.
    pub fn ensure_portable(&self, allow_local: bool) -> anyhow::Result<()> {
        anyhow::ensure!(self.version == 1, "unsupported VM config version");
        anyhow::ensure!(
            self.vm.kernel.is_none()
                && self.vm.attachments.is_empty()
                && self.vm.egress_policy.is_none(),
            "use kernel, asset and egress policy aliases, not catalog filenames or IDs"
        );
        anyhow::ensure!(
            self.vm.socket.is_none(),
            "external socket configurations cannot be exported or imported"
        );
        for asset in self
            .vm
            .rootfs
            .iter()
            .chain(self.vm.initrd.iter())
            .chain(self.vm.drives.iter().map(|drive| &drive.asset))
        {
            anyhow::ensure!(
                !matches!(asset, Asset::Kernel { .. })
                    && (allow_local || !matches!(asset, Asset::Local { .. })),
                "local disk paths cannot be exported or imported; use an OCI image or verified remote disk"
            );
        }
        if let Some(alias) = &self.kernel_alias {
            crate::ensure_asset_alias(alias)?;
        }
        if let Some(alias) = &self.egress_policy_alias {
            crate::ensure_asset_alias(alias)?;
            anyhow::ensure!(
                self.vm.egress.is_none(),
                "choose an egress policy alias or legacy inline policy, not both"
            );
        }
        for attachment in &self.attachments {
            crate::ensure_asset_alias(&attachment.alias)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigAttachment {
    pub alias: String,
    pub destination: String,
    #[serde(default)]
    pub uid: u32,
    #[serde(default)]
    pub gid: u32,
    /// Octal permissions as an integer; a hand-written document may omit it for 0644.
    #[serde(default = "default_attachment_mode")]
    pub mode: u32,
}
fn default_attachment_mode() -> u32 {
    0o644
}
impl ConfigAttachment {
    pub fn resolve(&self, id: String) -> AssetAttachment {
        AssetAttachment {
            asset_id: id,
            destination: self.destination.clone(),
            uid: self.uid,
            gid: self.gid,
            mode: self.mode,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VmConfigImport {
    pub toml: String,
    pub name: Option<String>,
    /// Keep the document's guest address instead of taking a suggestion; fails when taken.
    #[serde(default)]
    pub keep_address: bool,
}

#[derive(Debug, Serialize)]
pub struct VmConfigPreview {
    pub name: String,
    pub references: Vec<ConfigReference>,
    pub address: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct ConfigReference {
    pub kind: String,
    pub alias: String,
}

#[cfg(test)]
#[path = "vm_config_tests.rs"]
mod tests;

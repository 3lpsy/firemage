use crate::{Asset, AssetAttachment, VmSpec};
use serde::{Deserialize, Serialize};

/// Portable catalog references use aliases; resolved credentials are never included.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VmConfigDocument {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<crate::ConfigServiceAttachment>,
    pub version: u32,
    pub kernel_alias: Option<String>,
    #[serde(default, alias = "egress_policy_alias")]
    pub egress_policy_aliases: crate::PolicyAttachments,
    /// Asset whose text is the userdata script; the raw spec holds its ID in `userdata_asset`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub userdata_alias: Option<String>,
    #[serde(default)]
    pub attachments: Vec<ConfigAttachment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<crate::ConfigMount>,
    pub vm: VmSpec,
}

impl VmConfigDocument {
    /// Portability gate: aliases instead of catalog ids, no attached socket, no catalog kernel
    /// as a disk. `allow_local` admits `Asset::Local` disks (manifests); exports refuse them.
    pub fn ensure_portable(&self, allow_local: bool) -> anyhow::Result<()> {
        firemage_errors::ensure_valid!(self.version == 1, "unsupported VM config version");
        firemage_errors::ensure_valid!(
            self.vm.services.is_empty()
                && self.vm.mounts.is_empty()
                && self.vm.kernel.is_none()
                && self.vm.attachments.is_empty()
                && self.vm.userdata_asset.is_none()
                && self.vm.egress_policies.is_empty(),
            "use kernel, asset, mount and egress policy aliases, not catalog filenames or IDs"
        );
        firemage_errors::ensure_valid!(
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
            firemage_errors::ensure_valid!(
                !matches!(asset, Asset::Kernel { .. })
                    && (allow_local || !matches!(asset, Asset::Local { .. })),
                "local disk paths cannot be exported or imported; use an OCI image or verified remote disk"
            );
        }
        if let Some(alias) = &self.kernel_alias {
            crate::ensure_asset_alias(alias)?;
        }
        self.egress_policy_aliases
            .ensure_valid(crate::ensure_asset_alias)?;
        if !self.egress_policy_aliases.is_empty() {
            firemage_errors::ensure_valid!(
                self.vm.egress.is_none(),
                "choose an egress policy alias or legacy inline policy, not both"
            );
        }
        if let Some(alias) = &self.userdata_alias {
            crate::ensure_asset_alias(alias)?;
            firemage_errors::ensure_valid!(
                self.vm.userdata.is_none(),
                "choose inline userdata or a userdata asset alias, not both"
            );
        }
        firemage_errors::ensure_valid!(self.mounts.len() <= 32, "too many mount attachments");
        let mut names = std::collections::BTreeSet::new();
        let mut mounts = Vec::with_capacity(self.mounts.len());
        for (index, mount) in self.mounts.iter().enumerate() {
            mount.validate()?;
            firemage_errors::ensure_valid!(names.insert(&mount.name), "duplicate mount alias");
            mounts.push(mount.resolve(format!("00000000-0000-4000-8000-{index:012x}")));
        }
        crate::validate_mount_attachments(&mounts)?;
        firemage_errors::ensure_valid!(self.services.len() <= 32, "too many service attachments");
        let mut services = std::collections::BTreeSet::new();
        for service in &self.services {
            service.ensure_valid()?;
            firemage_errors::ensure_valid!(
                services.insert((&service.name, &service.route)),
                "duplicate service attachment"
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_id: Option<String>,
    #[serde(default)]
    pub refresh: crate::AssetRefreshPolicy,
    #[serde(default)]
    pub install: crate::AssetInstallPolicy,
    #[serde(default)]
    pub directory_mode: crate::AssetDirectoryMode,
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
            attachment_id: self.attachment_id.clone(),
            refresh: self.refresh,
            install: self.install,
            directory_mode: self.directory_mode,
            asset_id: id,
            destination: self.destination.clone(),
            uid: self.uid,
            gid: self.gid,
            mode: self.mode,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VmConfigImport {
    pub toml: String,
    pub name: Option<String>,
    /// Keep the document's guest address instead of taking a suggestion; fails when taken.
    #[serde(default)]
    pub keep_address: bool,
    /// Replacing an existing VM whose document names a different root image rebuilds its
    /// root disk first; volumes are kept and root data is lost.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rebuild: bool,
}

/// The document holds environment values and userdata; only its size prints.
impl std::fmt::Debug for VmConfigImport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VmConfigImport")
            .field("toml", &firemage_redact::Len(self.toml.len()))
            .field("name", &self.name)
            .field("keep_address", &self.keep_address)
            .field("rebuild", &self.rebuild)
            .finish()
    }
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
mod tests;

use crate::{Asset, BootFile, Drive, NetworkAttachment, VmKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

fn cpus() -> u8 {
    1
}
fn memory() -> u32 {
    256
}
fn boot_args() -> String {
    "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw".into()
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VmSpec {
    /// Legacy port and limits override; attached SOCKS allow rules select active transports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socks_listener: Option<firemage_egress_policy::SocksListener>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<crate::ServiceAttachment>,
    #[serde(default)]
    pub security: crate::VmSecurity,
    pub name: String,
    /// One line of plain text shown beside the name; omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Persistent or Job; `None` in older documents, resolved by `kind()` and stored explicitly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<VmKind>,
    /// Jobs: finished runs to keep, newest first; unset keeps every run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_latest: Option<u32>,
    #[serde(default)]
    pub terminal: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_terminal: Option<crate::WebTerminal>,
    /// Starts guest control; features that need the helper enable it independently.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub guest_agent: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<crate::AttachmentDefinition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount_init: Option<MountInit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workload: Option<crate::Workload>,
    pub kernel: Option<Asset>,
    pub rootfs: Option<Asset>,
    pub initrd: Option<Asset>,
    #[serde(default = "cpus")]
    pub vcpus: u8,
    #[serde(default = "memory")]
    pub memory_mib: u32,
    #[serde(default, skip_serializing_if = "super::MemoryManagement::is_empty")]
    pub memory_management: super::MemoryManagement,
    #[serde(default = "boot_args")]
    pub boot_args: String,
    pub socket: Option<PathBuf>,
    pub network: Option<NetworkAttachment>,
    #[serde(default)]
    pub egress: Option<firemage_egress_policy::EgressPolicy>,
    #[serde(default, alias = "egress_policy")]
    pub egress_policies: crate::PolicyAttachments,
    #[serde(default = "default_egress_http_port")]
    pub egress_http_port: u16,
    /// Network monitoring for this VM; omitted when off so older readers accept the document.
    #[serde(default, skip_serializing_if = "crate::MonitoringSpec::is_off")]
    pub monitoring: crate::MonitoringSpec,
    #[serde(default)]
    pub environment: BTreeMap<String, crate::EnvironmentValue>,
    pub metadata: Option<Value>,
    pub userdata: Option<String>,
    /// Owner's catalog asset whose text is the userdata script; exclusive with `userdata`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub userdata_asset: Option<String>,
    #[serde(default, skip_serializing_if = "crate::AssetRefreshPolicy::is_cached")]
    pub userdata_asset_refresh: crate::AssetRefreshPolicy,
    #[serde(default)]
    pub files: Vec<BootFile>,
    #[serde(default)]
    pub attachments: Vec<crate::AssetAttachment>,
    #[serde(default)]
    pub secret_attachments: Vec<crate::SecretAttachment>,
    #[serde(default)]
    pub drives: Vec<Drive>,
    /// VM-private disks kept across rebuilds; omitted when empty so older readers accept it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<super::Volume>,
}
impl VmSpec {
    /// Guest proxy endpoint used by boot environment and legacy inline policy imports.
    pub fn guest_proxy_port(&self) -> u16 {
        self.egress
            .as_ref()
            .and_then(|policy| policy.http.as_ref())
            .map(|http| http.port)
            .unwrap_or(self.egress_http_port)
    }
    pub fn is_managed_oci(&self) -> bool {
        self.socket.is_none() && matches!(self.rootfs, Some(Asset::Oci { .. }))
    }
    /// Effective kind: explicit `kind`, else a legacy workload mode, else the OCI rule.
    pub fn kind(&self) -> VmKind {
        self.kind.unwrap_or_else(|| {
            VmKind::implied(
                self.is_managed_oci(),
                self.workload.as_ref().and_then(|w| w.legacy_mode),
            )
        })
    }
    /// Stores the effective kind explicitly and drops the legacy workload mode.
    pub fn normalize_kind(&mut self) {
        self.kind = Some(self.kind());
        if let Some(workload) = &mut self.workload {
            workload.legacy_mode = None;
            if workload.is_empty() {
                self.workload = None;
            }
        }
    }
    /// Only the newer managed OCI init sources `workload.sh`; Persistent OCI guests, command
    /// overrides and TTY workloads need it, a plain Job runs the image command with any init.
    pub fn is_seed_init_required(&self) -> bool {
        self.is_managed_oci()
            && (self.kind() == VmKind::Persistent
                || self
                    .workload
                    .as_ref()
                    .is_some_and(|w| w.command.is_some() || w.tty))
    }
}
fn default_egress_http_port() -> u16 {
    3128
}
/// Userdata, metadata, environment, files, argv and asset URLs can hold credentials; only
/// the shape prints.
impl std::fmt::Debug for VmSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use firemage_redact::Items;
        f.debug_struct("VmSpec")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("vcpus", &self.vcpus)
            .field("memory_mib", &self.memory_mib)
            .field("memory_management", &self.memory_management)
            .field("environment", &Items(self.environment.len()))
            .field("files", &Items(self.files.len()))
            .field("mounts", &Items(self.mounts.len()))
            .field("drives", &Items(self.drives.len()))
            .field("volumes", &Items(self.volumes.len()))
            .finish_non_exhaustive()
    }
}

/// BYO init starts the file service before its cgroup-managed workload runner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MountInit {
    ManagedV1,
}

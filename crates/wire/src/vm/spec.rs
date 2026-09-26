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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VmSpec {
    #[serde(default)]
    pub security: crate::VmSecurity,
    pub name: String,
    /// Persistent or Job; `None` in older documents, resolved by `kind()` and stored explicitly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<VmKind>,
    #[serde(default)]
    pub terminal: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_terminal: Option<crate::WebTerminal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workload: Option<crate::Workload>,
    pub kernel: Option<Asset>,
    pub rootfs: Option<Asset>,
    pub initrd: Option<Asset>,
    #[serde(default = "cpus")]
    pub vcpus: u8,
    #[serde(default = "memory")]
    pub memory_mib: u32,
    #[serde(default = "boot_args")]
    pub boot_args: String,
    pub socket: Option<PathBuf>,
    pub network: Option<NetworkAttachment>,
    #[serde(default)]
    pub egress: Option<firemage_egress_policy::EgressPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub egress_policy: Option<String>,
    #[serde(default = "default_egress_http_port")]
    pub egress_http_port: u16,
    /// Network monitoring for this VM; omitted when off so older readers accept the document.
    #[serde(default, skip_serializing_if = "crate::MonitoringSpec::is_off")]
    pub monitoring: crate::MonitoringSpec,
    #[serde(default)]
    pub environment: BTreeMap<String, crate::EnvironmentValue>,
    pub metadata: Option<Value>,
    pub userdata: Option<String>,
    #[serde(default)]
    pub files: Vec<BootFile>,
    #[serde(default)]
    pub attachments: Vec<crate::AssetAttachment>,
    #[serde(default)]
    pub secret_attachments: Vec<crate::SecretAttachment>,
    #[serde(default)]
    pub drives: Vec<Drive>,
}
impl VmSpec {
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
            if workload.command.is_none() {
                self.workload = None;
            }
        }
    }
    /// Only the newer managed OCI init sources `workload.sh`; Persistent OCI guests and
    /// command overrides need it, a plain Job runs the image command with any init.
    pub fn is_seed_init_required(&self) -> bool {
        self.is_managed_oci()
            && (self.kind() == VmKind::Persistent
                || self.workload.as_ref().is_some_and(|w| w.command.is_some()))
    }
    pub fn validate(&self) -> anyhow::Result<()> {
        crate::ensure_name(&self.name)?;
        anyhow::ensure!(
            self.kind() == VmKind::Persistent || self.socket.is_none(),
            "Job VMs require a managed VM; attached sockets cannot be isolated per run"
        );
        for asset in self
            .kernel
            .iter()
            .chain(self.rootfs.iter())
            .chain(self.initrd.iter())
            .chain(self.drives.iter().map(|drive| &drive.asset))
        {
            asset.validate()?;
        }
        anyhow::ensure!(
            self.rootfs
                .iter()
                .chain(self.initrd.iter())
                .chain(self.drives.iter().map(|drive| &drive.asset))
                .all(|asset| !matches!(asset, Asset::Kernel { .. })),
            "catalog kernel references are only valid in the kernel field"
        );
        self.security.validate(self.vcpus)?;
        anyhow::ensure!(
            self.socket.is_some() == (self.security.mode == crate::IsolationMode::External),
            "attached sockets require explicit external isolation mode; external mode requires a socket"
        );
        anyhow::ensure!(
            !self.terminal || self.socket.is_none(),
            "terminal input requires a managed VM"
        );
        if let Some(terminal) = &self.web_terminal {
            anyhow::ensure!(self.socket.is_none(), "web terminal requires a managed VM");
            terminal.validate()?;
        }
        crate::validate_environment(&self.environment)?;
        if let Some(workload) = &self.workload {
            workload.validate()?;
            anyhow::ensure!(
                self.socket.is_none() && matches!(self.rootfs, Some(Asset::Oci { .. })),
                "workload settings require a managed OCI rootfs; other images must run and stop their main program in their own guest init"
            );
        }
        if let Some(egress) = &self.egress {
            egress.validate()?;
            anyhow::ensure!(
                self.network.is_some() && self.socket.is_none(),
                "egress requires a managed VM and a Firemage-only network"
            );
        }
        if let Some(policy) = &self.egress_policy {
            crate::ensure_asset_id(policy)?;
            anyhow::ensure!(
                self.egress.is_none(),
                "choose a catalog policy or inline egress, not both"
            );
            anyhow::ensure!(
                self.network.is_some() && self.socket.is_none(),
                "egress requires a managed VM and a Firemage-only network"
            );
        }
        anyhow::ensure!(
            self.egress_http_port >= 1024,
            "egress HTTP port must be at least 1024"
        );
        anyhow::ensure!(
            self.monitoring.is_off() || (self.network.is_some() && self.socket.is_none()),
            "network monitoring requires a managed VM with a network interface"
        );
        anyhow::ensure!((1..=32).contains(&self.vcpus), "vcpus must be 1-32");
        anyhow::ensure!(
            (64..=1_048_576).contains(&self.memory_mib),
            "memory_mib must be 64-1048576"
        );
        anyhow::ensure!(
            self.boot_args.len() <= 4096 && !self.boot_args.contains('\0'),
            "invalid boot arguments"
        );
        anyhow::ensure!(
            self.metadata.is_none() || self.network.is_some(),
            "MMDS requires a network interface; use an isolated network"
        );
        anyhow::ensure!(
            self.files.len() + self.attachments.len() + self.secret_attachments.len() <= 256,
            "at most 256 boot files are allowed"
        );
        anyhow::ensure!(
            self.userdata
                .as_ref()
                .is_none_or(|data| data.len() <= 4 * 1024 * 1024),
            "userdata exceeds 4 MiB"
        );
        let mut paths = std::collections::HashSet::new();
        for file in &self.files {
            anyhow::ensure!(
                paths.insert(&file.path)
                    && file.path != "user-data"
                    && file.path != "firemage"
                    && !file.path.starts_with("firemage/"),
                "duplicate or reserved boot file path"
            );
            file.validate()?;
        }
        let mut destinations = std::collections::HashSet::new();
        for destination in self
            .files
            .iter()
            .filter_map(|file| file.destination.as_deref())
        {
            anyhow::ensure!(
                destinations.insert(destination),
                "duplicate guest file destination"
            );
        }
        for attachment in &self.attachments {
            attachment.validate()?;
            anyhow::ensure!(
                destinations.insert(&attachment.destination),
                "duplicate guest file destination"
            );
        }
        for attachment in &self.secret_attachments {
            attachment.validate()?;
            anyhow::ensure!(
                destinations.insert(&attachment.destination),
                "duplicate guest file destination"
            );
        }
        let mut ids = std::collections::HashSet::from(["rootfs", "seed"]);
        for drive in &self.drives {
            crate::ensure_name(&drive.id)?;
            anyhow::ensure!(ids.insert(&drive.id), "duplicate or reserved drive id");
        }
        if let Some(net) = &self.network {
            crate::ensure_name(&net.network)?;
            let parts: Vec<_> = net.mac.split(':').collect();
            anyhow::ensure!(
                parts.len() == 6
                    && parts
                        .iter()
                        .all(|p| p.len() == 2 && u8::from_str_radix(p, 16).is_ok())
                    && u8::from_str_radix(parts[0], 16)? & 1 == 0,
                "invalid unicast MAC address"
            );
        }
        Ok(())
    }
}
fn default_egress_http_port() -> u16 {
    3128
}

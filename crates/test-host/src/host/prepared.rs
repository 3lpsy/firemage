//! One prepared host: a root-owned state directory holding the candidate binaries, the pinned
//! VMM, kernel and root filesystem, and the identity range every session uses.

use super::{IdRange, Vmm, ensure_kvm, ensure_tools};
use crate::guest::{self, GuestFile};
use anyhow::{Context, bail};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

pub struct HostInputs<'a> {
    /// A short name for the state directory and cgroups, such as `acceptance`.
    pub tag: &'a str,
    pub firemage: &'a Path,
    pub guest_helper: &'a Path,
    /// `firemage --version` must print exactly `firemage <version>`.
    pub version: &'a str,
    /// Extra files baked into the shared guest root filesystem.
    pub guest_files: &'a [GuestFile],
}

/// Disjoint host resources for one server session so sessions can run concurrently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionSlot {
    pub ids: IdRange,
    pub route_table: u32,
    pub rule_priority: u32,
}

const BASE_ROUTE_TABLE: u32 = 61822;
const BASE_RULE_PRIORITY: u32 = 100;
const SLOT_IDS: u32 = 64;

#[derive(Debug)]
pub struct Host {
    pub tag: String,
    /// `/var/lib/firemage-<tag>-<pid>`: disk-backed, unlike the guest's tmpfs `/tmp`.
    pub root: PathBuf,
    pub firemage: PathBuf,
    pub guest_helper: PathBuf,
    pub vmm: Vmm,
    pub kernel: PathBuf,
    pub rootfs: PathBuf,
    pub alpine_tar: PathBuf,
    pub ids: IdRange,
}

impl Host {
    /// Requires root. Installs missing tools, then fetches and builds every pinned input.
    pub fn prepare(inputs: &HostInputs<'_>) -> anyhow::Result<Self> {
        ensure_tools()?;
        ensure_kvm()?;
        let tag = format!("{}-{}", inputs.tag, std::process::id());
        let root = PathBuf::from(format!("/var/lib/firemage-{tag}"));
        std::fs::create_dir(&root).with_context(|| format!("create {}", root.display()))?;
        Self::populate(inputs, tag, root.clone()).inspect_err(|_| {
            let _ = std::fs::remove_dir_all(&root);
        })
    }

    fn populate(inputs: &HostInputs<'_>, tag: String, root: PathBuf) -> anyhow::Result<Self> {
        // Workers and jailed VMs run under the reserved range and must traverse to their files.
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755))?;
        let scratch = root.join("scratch");
        let vmm_scratch = scratch.join("vmm");
        let rootfs_scratch = scratch.join("rootfs");
        std::fs::create_dir_all(&vmm_scratch)?;
        std::fs::create_dir_all(&rootfs_scratch)?;
        let bin = root.join("bin");
        let firemage = install(inputs.firemage, &bin.join("firemage"))?;
        let guest_helper = install(inputs.guest_helper, &bin.join("firemage-guest"))?;
        ensure_version(&firemage, inputs.version)?;
        let ids = IdRange::unused(1024)?;
        let kernel = root.join("vmlinux");
        let rootfs = root.join("rootfs.ext4");
        let alpine_tar = root.join("alpine.tar.gz");
        let mut files = vec![GuestFile {
            source: guest_helper.clone(),
            destination: "/usr/local/bin/firemage-guest",
            mode: 0o755,
        }];
        files.extend_from_slice(inputs.guest_files);
        // Download and build the three independent pinned inputs concurrently.
        let vmm = std::thread::scope(|scope| -> anyhow::Result<Vmm> {
            let vmm = scope.spawn(|| Vmm::install(&vmm_scratch, &bin));
            let kernel_fetch = scope.spawn(|| crate::host::fetch_pinned(guest::KERNEL, &kernel));
            let rootfs_build =
                scope.spawn(|| guest::build_rootfs(&rootfs_scratch, &rootfs, &alpine_tar, &files));
            let vmm = vmm
                .join()
                .map_err(|_| anyhow::anyhow!("VMM install panicked"))??;
            kernel_fetch
                .join()
                .map_err(|_| anyhow::anyhow!("kernel fetch panicked"))??;
            rootfs_build
                .join()
                .map_err(|_| anyhow::anyhow!("rootfs build panicked"))??;
            Ok(vmm)
        })?;
        std::fs::remove_dir_all(&scratch)?;
        Ok(Self {
            firemage,
            guest_helper,
            vmm,
            kernel,
            rootfs,
            alpine_tar,
            ids,
            tag,
            root,
        })
    }

    /// Full host identity range and default routing tuple for a single-session run.
    pub fn default_slot(&self) -> SessionSlot {
        SessionSlot {
            ids: self.ids,
            route_table: BASE_ROUTE_TABLE,
            rule_priority: BASE_RULE_PRIORITY,
        }
    }

    /// Disjoint identity slice, route table and rule priority for concurrent session `index`.
    pub fn slot(&self, index: u32) -> anyhow::Result<SessionSlot> {
        Ok(SessionSlot {
            ids: self.ids.slice(index, SLOT_IDS)?,
            route_table: BASE_ROUTE_TABLE + index,
            rule_priority: BASE_RULE_PRIORITY + index,
        })
    }

    /// Removes the state directory, refusing while anything is mounted below it.
    pub fn close(self) -> anyhow::Result<()> {
        crate::cleanup::remove_state(&self.root)
    }
}

fn ensure_version(firemage: &Path, version: &str) -> anyhow::Result<()> {
    let mut command = Command::new(firemage);
    command.arg("--version");
    let output = crate::process::checked(&mut command, Duration::from_secs(30))?;
    let printed = String::from_utf8_lossy(&output.stdout);
    if printed.trim() != format!("firemage {version}") {
        bail!(
            "the bundled host prints `{}`, not firemage {version}",
            printed.trim()
        );
    }
    Ok(())
}

fn install(source: &Path, destination: &Path) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(destination.parent().context("binary directory")?)?;
    std::fs::copy(source, destination)
        .with_context(|| format!("copy {} to {}", source.display(), destination.display()))?;
    std::fs::set_permissions(destination, std::fs::Permissions::from_mode(0o755))?;
    Ok(destination.to_owned())
}

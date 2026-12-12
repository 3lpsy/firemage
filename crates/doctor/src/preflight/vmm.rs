use super::probes::on_path;
use crate::{Check, Scope, scope::is_custom_vmm};
use firemage_config::Server;
use firemage_wire::FindingSeverity::{Fail, Warn};
use std::path::{Path, PathBuf};

/// Install advice for Firecracker and the jailer, which must sit on a trusted path.
pub(crate) const TRUSTED_INSTALL: &str = "install it with `install -m 755 -o root -g root FILE PATH`; every parent must be root-owned and not group/world writable";

/// Host facts the VMM and seed-tool rules read; gathered for every scope.
#[derive(Clone, Debug)]
pub struct VmmFacts {
    pub is_kvm: bool,
    /// The resolved Firecracker executable, or why it cannot be used.
    pub firecracker: Result<PathBuf, String>,
    /// Whether that executable is statically linked, as the jail requires.
    pub firecracker_static: Result<(), String>,
    pub has_mkfs: bool,
    pub has_debugfs: bool,
    pub has_e2fsck: bool,
    pub has_resize2fs: bool,
    /// The tool `full` extraction isolation lacks, if any.
    pub missing_extraction_tool: Option<&'static str>,
}

impl VmmFacts {
    pub fn gather(config: &Server) -> Self {
        let firecracker = config
            .firecracker
            .clone()
            .unwrap_or_else(|| "firecracker".into());
        let firecracker = firemage_runtime_host_checks::executable(&firecracker)
            .map_err(|error| format!("{}: {error}", firecracker.display()));
        // Reads the ELF header only; nothing runs.
        let firecracker_static = match &firecracker {
            Ok(path) => firemage_firecracker::ensure_static(path).map_err(|e| e.to_string()),
            Err(_) => Ok(()),
        };
        Self {
            is_kvm: super::probes::is_kvm_available(),
            firecracker,
            firecracker_static,
            has_mkfs: on_path("mkfs.ext4").is_some(),
            has_debugfs: on_path("debugfs").is_some(),
            has_e2fsck: on_path("e2fsck").is_some(),
            has_resize2fs: on_path("resize2fs").is_some(),
            missing_extraction_tool: [
                ("bubblewrap", ["/usr/bin/bwrap", "/bin/bwrap"]),
                ("ldd", ["/usr/bin/ldd", "/bin/ldd"]),
            ]
            .into_iter()
            .find(|(_, paths)| !paths.iter().any(|path| Path::new(path).is_file()))
            .map(|(tool, _)| tool),
        }
    }
}

/// kvm, firecracker, ext4 tools, extraction and trusted rows for `scope`.
pub fn rules(facts: &VmmFacts, config: &Server, scope: &Scope) -> Vec<Check> {
    let kvm = if facts.is_kvm {
        Check::ok("kvm", "/dev/kvm is readable and writable")
    } else {
        // A custom VMM harness (tests) never opens /dev/kvm; a real Firecracker must.
        let severity = if is_custom_vmm(config) { Warn } else { Fail };
        Check::finding("kvm", severity, "/dev/kvm is not readable and writable").with_fix(
            "enable virtualization, load kvm_intel or kvm_amd, and give the service user access to /dev/kvm",
        )
    };
    let firecracker = match (&facts.firecracker, &facts.firecracker_static) {
        (Ok(path), _) if scope.jailed && path.file_name().is_none_or(|n| n != "firecracker") => {
            Check::fail(
                "firecracker",
                "jailed VMs need an executable named firecracker",
            )
            .with_fix("point firecracker at the release binary named firecracker")
        }
        (Ok(_), Err(error)) if scope.jailed => Check::fail("firecracker", error)
            .with_fix("install the official Firecracker release binaries"),
        (Ok(path), _) => Check::ok("firecracker", path.display().to_string()),
        (Err(error), _) => Check::fail("firecracker", error).with_fix(TRUSTED_INSTALL),
    };
    let tool = |id: &'static str, present: bool, message: &str| {
        let severity = if scope.managed { Fail } else { Warn };
        if present {
            Check::ok(id, format!("{id} is in PATH"))
        } else {
            Check::finding(id, severity, message).with_fix("install e2fsprogs")
        }
    };
    let isolation = config.extraction_isolation();
    let extraction = if !isolation.is_full() {
        Check::warn(
            "extraction",
            format!("extraction_isolation = {isolation}: guest disk reads are not fully sandboxed"),
        )
        .with_fix("set extraction_isolation = full")
    } else if let Some(tool) = facts.missing_extraction_tool {
        Check::warn(
            "extraction",
            format!("{tool} not found; guest files and exit codes cannot be read unless extraction_isolation = none"),
        )
        .with_fix("install bubblewrap and ldd")
    } else {
        Check::ok("extraction", "full isolation with bubblewrap and ldd")
    };
    let trusted = match (scope.trusted, config.allow_trusted_vms == Some(true)) {
        (false, _) => Check::skip("trusted", "no trusted VMs in scope"),
        (true, true) => Check::ok("trusted", "allow_trusted_vms = true"),
        (true, false) => Check::fail(
            "trusted",
            "trusted VMs are disabled; set allow_trusted_vms = true",
        )
        .with_fix("set allow_trusted_vms = true"),
    };
    vec![
        kvm,
        firecracker,
        tool(
            "mkfs.ext4",
            facts.has_mkfs,
            "mkfs.ext4 not found in PATH; seed disks cannot be built",
        ),
        tool(
            "debugfs",
            facts.has_debugfs,
            "debugfs not found in PATH; seed disks cannot be built and guest files cannot be read",
        ),
        tool(
            "e2fsck",
            facts.has_e2fsck,
            "e2fsck not found in PATH; root disks cannot grow",
        ),
        tool(
            "resize2fs",
            facts.has_resize2fs,
            "resize2fs not found in PATH; root disks cannot grow",
        ),
        extraction,
        trusted,
    ]
}

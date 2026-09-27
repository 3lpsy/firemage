use super::probes::{is_net_admin, is_net_raw, is_root, is_writable, nft_log_group_probe, on_path};
use crate::{Report, Scope};
use firemage_config::Server;
use firemage_wire::FindingSeverity;
use std::path::Path;

/// Privilege and tooling checks for `scope`; nothing here touches VM state.
pub fn report(config: &Server, scope: &Scope) -> Report {
    use FindingSeverity::{Fail, Warn};
    let mut report = Report::default();
    let custom_vmm = config
        .firecracker_args
        .as_ref()
        .is_some_and(|a| !a.is_empty());
    if !crate::is_kvm_available() {
        // A custom VMM harness (tests) never opens /dev/kvm; a real Firecracker must.
        let severity = if custom_vmm { Warn } else { Fail };
        report.add("kvm", severity, "/dev/kvm is not readable and writable");
    }
    let firecracker = config
        .firecracker
        .clone()
        .unwrap_or_else(|| "firecracker".into());
    match firemage_runtime::executable(&firecracker) {
        Ok(path) if scope.jailed && path.file_name().is_none_or(|n| n != "firecracker") => {
            report.add(
                "firecracker",
                Fail,
                "jailed VMs need an executable named firecracker",
            );
        }
        Ok(_) => {}
        Err(error) => report.add(
            "firecracker",
            Fail,
            format!("{}: {error}", firecracker.display()),
        ),
    }
    if on_path("mkfs.ext4").is_none() {
        let severity = if scope.managed { Fail } else { Warn };
        report.add(
            "mkfs.ext4",
            severity,
            "mkfs.ext4 not found in PATH; seed disks cannot be built",
        );
    }
    if on_path("debugfs").is_none() {
        report.add(
            "debugfs",
            Warn,
            "debugfs not found in PATH; guest files and exit codes cannot be read",
        );
    }
    let isolation = config.extraction_isolation();
    if !isolation.is_full() {
        report.add(
            "extraction",
            Warn,
            format!("extraction_isolation = {isolation}: guest disk reads are not fully sandboxed"),
        );
    } else if let Some(tool) = [
        ("bubblewrap", ["/usr/bin/bwrap", "/bin/bwrap"]),
        ("ldd", ["/usr/bin/ldd", "/bin/ldd"]),
    ]
    .into_iter()
    .find(|(_, paths)| !paths.iter().any(|path| Path::new(path).is_file()))
    .map(|(tool, _)| tool)
    {
        report.add(
            "extraction",
            Warn,
            format!("{tool} not found; guest files and exit codes cannot be read unless extraction_isolation = none"),
        );
    }
    if scope.jailed {
        if !is_root() {
            report.add("root", Fail, "jailed VMs require root");
        }
        let jailer = config.jailer.clone().unwrap_or_else(|| "jailer".into());
        if let Err(error) = firemage_runtime::executable(&jailer) {
            report.add("jailer", Fail, format!("{}: {error}", jailer.display()));
        }
        match (config.jailer_uid_base, config.jailer_uid_count) {
            (Some(base), Some(count)) => {
                if let Err(error) = firemage_runtime::ensure_reserved_range(base, count) {
                    report.add("jailer", Fail, error.to_string());
                }
            }
            _ => report.add(
                "jailer",
                Fail,
                "jailer_uid_base and jailer_uid_count are required",
            ),
        }
        // The jail base lives under the data directory, whose whole ancestry must be trusted.
        if let Err(error) = firemage_runtime::ensure_trusted_path(&config.data_dir()) {
            report.add("data-dir", Fail, error.to_string());
        }
        if !Path::new("/sys/fs/cgroup/cgroup.controllers").is_file() {
            report.add(
                "cgroup2",
                Fail,
                "cgroup v2 is not mounted at /sys/fs/cgroup",
            );
        } else {
            let parent = Path::new("/sys/fs/cgroup")
                .join(config.jailer_cgroup_parent.as_deref().unwrap_or("firemage"));
            let target = if parent.is_dir() {
                parent
            } else {
                "/sys/fs/cgroup".into()
            };
            if !is_writable(&target) {
                report.add(
                    "cgroup2",
                    Fail,
                    format!("{} is not writable", target.display()),
                );
            }
        }
    }
    if scope.network {
        if !is_root() && !is_net_admin() {
            report.add(
                "net-admin",
                Fail,
                "CAP_NET_ADMIN is required for TAP devices and nftables",
            );
        }
        if !Path::new("/dev/net/tun").exists() {
            report.add("net-admin", Fail, "/dev/net/tun is missing");
        }
        for tool in ["ip", "nft"] {
            if on_path(tool).is_none() {
                report.add("net-admin", Fail, format!("{tool} not found in PATH"));
            }
        }
    }
    if scope.network {
        // Monitoring needs raw sockets, nflog and a netdev-family `log group` rule; a host
        // scope only warns since no VM may ever ask for it.
        let severity = if scope.monitoring { Fail } else { Warn };
        if !is_root() && !is_net_raw() {
            report.add(
                "net-raw",
                severity,
                "CAP_NET_RAW is required for network monitoring",
            );
        }
        if let Err(error) = firemage_netmon::nflog::probe() {
            report.add(
                "nflog",
                severity,
                format!("nflog is unavailable, denied traffic cannot be logged: {error}"),
            );
        }
        if let Err(error) = nft_log_group_probe() {
            report.add(
                "nft-log-group",
                severity,
                format!("nftables cannot install a netdev log group rule: {error}"),
            );
        }
    }
    if let Err(error) = firemage_runtime::ensure_socket_path_fits(&config.data_dir()) {
        report.add("sockets", Fail, error.to_string());
    }
    if scope.egress {
        let directory = config.data_dir().join("egress");
        if std::fs::create_dir_all(&directory).is_err() || !is_writable(&directory) {
            report.add(
                "egress",
                Fail,
                format!("{} is not writable", directory.display()),
            );
        }
    }
    if scope.trusted && config.allow_trusted_vms != Some(true) {
        report.add(
            "trusted",
            Fail,
            "trusted VMs are disabled; set allow_trusted_vms = true",
        );
    }
    if scope.local {
        let roots = config.local_asset_roots.as_deref().unwrap_or_default();
        if roots.is_empty() {
            report.add(
                "local-roots",
                Fail,
                "local disk paths require local_asset_roots",
            );
        }
        for root in roots {
            match std::fs::metadata(root) {
                Ok(meta) if !meta.is_dir() => {
                    report.add(
                        "local-roots",
                        Fail,
                        format!("{} is not a directory", root.display()),
                    );
                }
                Ok(meta) if scope.jailed && std::os::unix::fs::MetadataExt::uid(&meta) != 0 => {
                    report.add(
                        "local-roots",
                        Fail,
                        format!("{} must be root-owned for jailed VMs", root.display()),
                    );
                }
                Ok(_) => {}
                Err(error) => {
                    report.add("local-roots", Fail, format!("{}: {error}", root.display()))
                }
            }
        }
    }
    report
}

use firemage_config::Server;
use firemage_wire::{Asset, IsolationMode, VmSpec};

/// Which host capabilities a set of VMs needs; drives the checks `report` runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    pub jailed: bool,
    pub trusted: bool,
    /// Any VM whose process Firemage spawns (jailed or trusted).
    pub managed: bool,
    pub network: bool,
    /// A network attachment whose TAP and routes Firemage owns.
    pub managed_network: bool,
    pub egress: bool,
    pub local: bool,
    /// Any VM with network monitoring on (raw sockets and nflog).
    pub monitoring: bool,
    /// Smallest explicit `file_size_mib` among the jailed VMs, checked against the serial cap.
    pub jail_file_size_mib: Option<u64>,
}
impl Scope {
    /// Everything the host could be asked for by this configuration: jailed unless custom
    /// VMM arguments (trusted-only) are set, trusted when the policy allows it, networking.
    pub fn host(config: &Server) -> Self {
        Self {
            jailed: !is_custom_vmm(config),
            trusted: config.allow_trusted_vms == Some(true),
            managed: true,
            network: true,
            managed_network: true,
            egress: true,
            local: false,
            monitoring: true,
            jail_file_size_mib: None,
        }
    }
    pub fn from_specs<'a>(specs: impl IntoIterator<Item = &'a VmSpec>) -> Self {
        let mut scope = Self::default();
        for spec in specs {
            match spec.security.mode {
                IsolationMode::Jailed => {
                    scope.jailed = true;
                    if let Some(mib) = spec.security.file_size_mib {
                        scope.jail_file_size_mib =
                            Some(scope.jail_file_size_mib.map_or(mib, |m| m.min(mib)));
                    }
                }
                IsolationMode::Trusted => scope.trusted = true,
                IsolationMode::External => {}
            }
            scope.managed |= spec.socket.is_none();
            scope.network |= spec.network.is_some();
            scope.managed_network |= spec.network.is_some()
                && spec.socket.is_none()
                && spec.security.mode != IsolationMode::External;
            scope.egress |= spec.egress.is_some() || !spec.egress_policies.is_empty();
            scope.monitoring |= !spec.monitoring.is_off();
            scope.local |= spec
                .rootfs
                .iter()
                .chain(spec.initrd.iter())
                .chain(spec.drives.iter().map(|drive| &drive.asset))
                .any(|asset| matches!(asset, Asset::Local { .. }));
        }
        scope
    }
}

/// Custom VMM arguments mean a test harness, not a real Firecracker.
pub(crate) fn is_custom_vmm(config: &Server) -> bool {
    config
        .firecracker_args
        .as_ref()
        .is_some_and(|args| !args.is_empty())
}

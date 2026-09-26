use firemage_config::Server;
use firemage_wire::{Asset, FindingSeverity, HostFinding, IsolationMode, VmSpec};

/// Which host capabilities a set of VMs needs; drives the checks `report` runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    pub jailed: bool,
    pub trusted: bool,
    /// Any VM whose process Firemage spawns (jailed or trusted).
    pub managed: bool,
    pub network: bool,
    pub egress: bool,
    pub local: bool,
    /// Any VM with network monitoring on (raw sockets and nflog).
    pub monitoring: bool,
}
impl Scope {
    /// Everything the host could be asked for by this configuration: jailed unless custom
    /// VMM arguments (trusted-only) are set, trusted when the policy allows it, networking.
    pub fn host(config: &Server) -> Self {
        let custom_vmm = config
            .firecracker_args
            .as_ref()
            .is_some_and(|a| !a.is_empty());
        Self {
            jailed: !custom_vmm,
            trusted: config.allow_trusted_vms == Some(true),
            managed: true,
            network: true,
            egress: true,
            local: false,
            monitoring: true,
        }
    }
    pub fn from_specs<'a>(specs: impl IntoIterator<Item = &'a VmSpec>) -> Self {
        let mut scope = Self::default();
        for spec in specs {
            match spec.security.mode {
                IsolationMode::Jailed => scope.jailed = true,
                IsolationMode::Trusted => scope.trusted = true,
                IsolationMode::External => {}
            }
            scope.managed |= spec.socket.is_none();
            scope.network |= spec.network.is_some();
            scope.egress |= spec.egress.is_some() || spec.egress_policy.is_some();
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

#[derive(Debug, Default)]
pub struct Report {
    pub findings: Vec<HostFinding>,
}
impl Report {
    pub fn is_failing(&self) -> bool {
        self.findings
            .iter()
            .any(|finding| finding.severity == FindingSeverity::Fail)
    }
    pub(crate) fn add(
        &mut self,
        check: &'static str,
        severity: FindingSeverity,
        message: impl Into<String>,
    ) {
        self.findings.push(HostFinding {
            check: check.into(),
            severity,
            message: message.into(),
        });
    }
}

use crate::{Check, Scope, Status, preflight};
use firemage_config::Server;
use firemage_wire::HostFinding;

/// The direct-mode gate result: the warnings and failures of the preflight rules.
#[derive(Debug, Default)]
pub struct Report {
    pub findings: Vec<Check>,
}
impl Report {
    pub fn is_failing(&self) -> bool {
        self.findings
            .iter()
            .any(|finding| finding.status == Status::Fail)
    }
    pub fn host_findings(&self) -> Vec<HostFinding> {
        self.findings
            .iter()
            .filter_map(Check::host_finding)
            .collect()
    }
}

/// Privilege and tooling checks for `scope`; nothing here touches VM state. Gates
/// `vm start`, `vm create --start` and `apply` in direct mode, so it never runs version probes.
pub fn report(config: &Server, scope: &Scope) -> Report {
    Report {
        findings: preflight::checks(config, scope)
            .into_iter()
            .filter(Check::is_finding)
            .collect(),
    }
}

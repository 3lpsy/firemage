use crate::backend::Backend;
use firemage_engine::{Report, Scope};
use firemage_wire::FindingSeverity;

pub fn print(report: &Report) {
    for finding in &report.findings {
        let level = match finding.severity {
            FindingSeverity::Fail => "error",
            FindingSeverity::Warn => "warning",
        };
        eprintln!("preflight {level} [{}]: {}", finding.check, finding.message);
    }
}

/// Host-wide findings as warnings; catalog verbs continue regardless.
pub fn warn(backend: &Backend) {
    if let Some(direct) = backend.direct() {
        let config = direct.engine.config();
        print(&firemage_engine::report(config, &Scope::host(config)));
    }
}

/// Fails before any state changes when a finding is fatal for `scope`.
pub fn ensure(config: &firemage_config::Server, scope: &Scope) -> anyhow::Result<()> {
    let report = firemage_engine::report(config, scope);
    print(&report);
    anyhow::ensure!(
        !report.is_failing(),
        "host preflight failed; fix the findings above"
    );
    Ok(())
}

pub fn check(backend: &Backend, strict: bool) -> anyhow::Result<()> {
    let direct = backend.direct().expect("direct backend");
    let config = direct.engine.config();
    let report = firemage_engine::report(config, &Scope::host(config));
    print(&report);
    if report.findings.is_empty() {
        eprintln!("preflight ok");
    }
    anyhow::ensure!(
        !strict || report.findings.is_empty(),
        "preflight reported findings"
    );
    Ok(())
}

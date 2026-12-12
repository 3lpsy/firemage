use crate::backend::Backend;
use firemage_doctor::{Report, Scope, Status};

pub fn print(report: &Report) {
    for finding in &report.findings {
        let level = match finding.status {
            Status::Fail => "error",
            _ => "warning",
        };
        eprintln!("preflight {level} [{}]: {}", finding.id, finding.message);
        if let Some(fix) = &finding.fix {
            eprintln!("  fix: {fix}");
        }
    }
}

/// Host-wide findings as warnings; catalog verbs continue regardless.
pub fn warn(backend: &Backend) {
    if let Some(direct) = backend.direct() {
        let config = direct.engine.config();
        print(&firemage_doctor::report(config, &Scope::host(config)));
    }
}

/// Fails before any state changes when a finding is fatal for `scope`.
pub fn ensure(config: &firemage_config::Server, scope: &Scope) -> anyhow::Result<()> {
    let report = firemage_doctor::report(config, scope);
    print(&report);
    anyhow::ensure!(
        !report.is_failing(),
        "host preflight failed; fix the findings above"
    );
    Ok(())
}

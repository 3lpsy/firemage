use crate::{
    Check, Scope, Source, SourceView, Status, binaries, cgroups, check, hardware, listen, paths,
    preflight::{self, probes::is_root},
    scope::is_custom_vmm,
    tools,
};
use serde::Serialize;
use std::path::PathBuf;

/// The full host readiness report; `firemage doctor --json` prints it as is.
#[derive(Clone, Debug, Serialize)]
pub struct DoctorReport {
    pub version: &'static str,
    pub source: SourceView,
    pub data_dir: PathBuf,
    pub root: bool,
    pub summary: Summary,
    pub checks: Vec<Check>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub ok: usize,
    pub warn: usize,
    pub fail: usize,
    pub skip: usize,
}

impl DoctorReport {
    /// Any failure, or under `strict` any warning.
    pub fn is_failing(&self, strict: bool) -> bool {
        self.summary.fail > 0 || (strict && self.summary.warn > 0)
    }
}

/// Runs every check once for the host scope of the loaded configuration. Takes no lock and
/// opens no database; its only host changes are the transient nft and nflog probes, a brief
/// listen bind when nothing answers, and hardware socket connections.
pub async fn run(source: Source) -> DoctorReport {
    let loaded = source.load();
    let config = &loaded.config;
    let scope = Scope::host(config);
    let facts = preflight::Facts::gather(config, &scope);
    let mut checks = loaded.rows;
    checks.extend(preflight::rules(&facts, config, &scope));
    let firecracker = facts.vmm.firecracker.as_ref().ok();
    let jailer = facts
        .jail
        .as_ref()
        .and_then(|jail| jail.jailer.as_ref().ok());
    if !is_custom_vmm(config) {
        binaries::probe_versions(
            &mut checks,
            firecracker.map(PathBuf::as_path),
            jailer.map(PathBuf::as_path),
        )
        .await;
    }
    checks.push(binaries::firemage_binary());
    checks.push(cgroups::controllers(&scope));
    checks.push(cgroups::service_map(config));
    checks.extend(paths::checks(config));
    checks.extend(tools::checks(config));
    checks.extend(hardware::checks(config).await);
    checks.push(listen::check(config, loaded.view.kind == "direct").await);
    check::sort(&mut checks);
    let mut summary = Summary::default();
    for check in &checks {
        *match check.status {
            Status::Ok => &mut summary.ok,
            Status::Warn => &mut summary.warn,
            Status::Fail => &mut summary.fail,
            Status::Skip => &mut summary.skip,
        } += 1;
    }
    DoctorReport {
        version: env!("CARGO_PKG_VERSION"),
        data_dir: config.data_dir(),
        source: loaded.view,
        root: is_root(),
        summary,
        checks,
    }
}

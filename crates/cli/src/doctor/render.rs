use firemage_doctor::{DoctorReport, Status};
use std::fmt::Write;

/// The human table: a header naming the sources, one row per check with an indented fix
/// line under warnings and failures, and a closing summary.
pub fn table(report: &DoctorReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Firemage {} doctor ({} {}, data {}, {})",
        report.version,
        report.source.kind,
        report.source.config.display(),
        report.data_dir.display(),
        if report.root { "root" } else { "not root" }
    );
    let width = report
        .checks
        .iter()
        .map(|check| check.id.len())
        .max()
        .unwrap_or(5)
        + 2;
    let _ = writeln!(
        out,
        "{:<8}{:<width$}{:<10}DETAIL",
        "STATUS", "CHECK", "GROUP"
    );
    let indent = 8 + width + 10;
    for check in &report.checks {
        let status = match check.status {
            Status::Ok => "ok",
            Status::Warn => "warn",
            Status::Fail => "FAIL",
            Status::Skip => "skip",
        };
        let group: &str = check.group.into();
        let _ = writeln!(
            out,
            "{status:<8}{:<width$}{group:<10}{}",
            check.id, check.message
        );
        if let Some(fix) = &check.fix {
            let _ = writeln!(out, "{:indent$}fix: {fix}", "");
        }
    }
    let summary = &report.summary;
    let plural =
        |count: usize, word: &str| format!("{count} {word}{}", if count == 1 { "" } else { "s" });
    let _ = writeln!(
        out,
        "{} ok, {}, {}, {} skipped",
        summary.ok,
        plural(summary.warn, "warning"),
        plural(summary.fail, "failure"),
        summary.skip
    );
    out
}

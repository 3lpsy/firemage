use crate::args::DoctorFlags;
use std::io::Write;

/// Prints the report (a table, or JSON with `--json`) and exits 1 on a failure, or on a
/// warning under `--strict`. Every problem after argument parsing is a report row.
pub async fn run(source: firemage_doctor::Source, flags: DoctorFlags) -> anyhow::Result<()> {
    let report = firemage_doctor::run(source).await;
    let mut stdout = std::io::stdout().lock();
    if flags.json {
        writeln!(stdout, "{}", serde_json::to_string_pretty(&report)?)?;
    } else {
        write!(stdout, "{}", super::render::table(&report))?;
    }
    stdout.flush()?;
    if report.is_failing(flags.strict) {
        std::process::exit(1);
    }
    Ok(())
}

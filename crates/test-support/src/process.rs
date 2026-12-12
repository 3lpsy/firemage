use anyhow::Context;
use std::{io::Write, time::Duration};

/// The value after `name`; Firecracker-style options may appear anywhere in argv.
pub fn option<'a>(args: &'a [String], name: &str) -> anyhow::Result<&'a str> {
    let index = args
        .iter()
        .position(|arg| arg == name)
        .with_context(|| format!("missing {name}"))?;
    args.get(index + 1)
        .map(String::as_str)
        .with_context(|| format!("{name} needs a value"))
}

pub fn is_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|arg| arg == name)
}

/// Ends the process after `limit` so a fixture outlives no crashed test.
pub fn exit_after(limit: Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        std::process::exit(124);
    });
}

/// One flushed stdout line; tests wait on these to sequence their steps.
pub fn signal(line: &str) -> anyhow::Result<()> {
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "{line}")?;
    stdout.flush()?;
    Ok(())
}

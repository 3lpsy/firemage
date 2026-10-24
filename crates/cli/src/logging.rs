use crate::args::Command;
use anyhow::Context;
use firemage_config::LogFormat;
use firemage_logging::{Format, Profile};

/// `serve` logs lifecycle events at info; every other verb prints warnings and errors only.
pub fn profile(command: &Command) -> Profile {
    match command {
        Command::Serve(_) => Profile::Server,
        _ => Profile::Command,
    }
}

/// Starts writing the configured log file; a path that cannot be opened fails the command.
pub fn attach(config: &firemage_config::Server) -> anyhow::Result<()> {
    let Some(path) = &config.log_path else {
        return Ok(());
    };
    let format = match config.log_format.unwrap_or_default() {
        LogFormat::Text => Format::Text,
        LogFormat::Json => Format::Json,
    };
    firemage_logging::attach_file(path, format)
        .with_context(|| format!("cannot open log_path {}", path.display()))
}

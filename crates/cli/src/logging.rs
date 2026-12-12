use crate::args::Command;
pub use firemage_cli_support::logging::attach;
use firemage_logging::Profile;

/// `serve` logs lifecycle events at info; every other verb prints warnings and errors only.
pub fn profile(command: &Command) -> Profile {
    match command {
        Command::Serve(_) => Profile::Server,
        _ => Profile::Command,
    }
}

use clap::Subcommand;

#[derive(Subcommand)]
pub enum Command {
    /// List stored server profiles without their credentials.
    List,
    /// Show the connection this command would use, without its credentials.
    Show,
    /// Choose the profile commands use when no server is selected.
    Default {
        name: String,
    },
    Rename {
        old: String,
        new: String,
    },
    Remove {
        name: String,
    },
}

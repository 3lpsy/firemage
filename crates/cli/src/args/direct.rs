use clap::{Args, Subcommand};
use std::path::PathBuf;

/// Daemonless mode. Server flags (`-d` and friends) come before the verb and merge over
/// `<dir>/firemage.toml`; the global client and config options are ignored.
#[derive(Args)]
pub struct Direct {
    #[command(flatten)]
    pub server: Box<firemage_cli_config::ServerArgs>,
    #[command(subcommand)]
    pub command: DirectCommand,
}

// Parsed once; the shared resource tree is far larger than the direct-only verbs.
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand)]
pub enum DirectCommand {
    /// Create a self-contained data directory with its firemage.toml and secrets key.
    Init {
        /// Overwrite an existing firemage.toml.
        #[arg(long)]
        force: bool,
    },
    /// Check this host for the directory's settings without opening it; exits 1 on a failure.
    #[command(alias = "check")]
    Doctor(crate::args::DoctorFlags),
    /// Upsert every manifest resource, then run its VMs in order.
    Apply {
        manifest: PathBuf,
        #[arg(long)]
        no_run: bool,
        /// Skip VMs before this name (rerun after a fix).
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        quiet: bool,
        /// Rebuild the root disk of each existing VM whose document names a different root
        /// image; volumes are kept and root data is lost.
        #[arg(long)]
        rebuild: bool,
    },
    /// Stop everything, remove host state and delete the data directory.
    Dispose {
        #[arg(long)]
        yes: bool,
        /// Dispose a directory that has no firemage.toml but still holds firemage.db or server.lock.
        #[arg(long)]
        force: bool,
    },
    #[command(flatten)]
    Resource(crate::args::Resource),
}

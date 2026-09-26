use clap::{Args, Subcommand};
use std::path::PathBuf;

/// Daemonless mode. Server flags (`-d` and friends) come before the verb and merge over
/// `<dir>/firemage.toml`; the global client and config options are ignored.
#[derive(Args)]
pub struct Direct {
    #[command(flatten)]
    pub server: Box<firemage_config::Server>,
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
    /// Report privilege and tooling findings; --strict exits 1 on any finding.
    Check {
        #[arg(long)]
        strict: bool,
    },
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
    },
    /// Stop everything, remove host state and delete the data directory.
    Dispose {
        #[arg(long)]
        yes: bool,
        /// Dispose a directory that has no firemage.toml marker.
        #[arg(long)]
        force: bool,
    },
    #[command(flatten)]
    Resource(crate::args::Resource),
}

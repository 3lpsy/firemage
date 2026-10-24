use super::{ApiToken, ConfigCommand, Direct, Login, User};
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

/// Output and exit options shared by `doctor` and `direct doctor`.
#[derive(Args, Clone, Copy)]
pub struct DoctorFlags {
    /// Print the report as JSON instead of a table.
    #[arg(long)]
    pub json: bool,
    /// Exit 1 on warnings too.
    #[arg(long)]
    pub strict: bool,
}

#[derive(Args)]
pub struct Doctor {
    #[command(flatten)]
    pub flags: DoctorFlags,
    #[command(flatten)]
    pub server: firemage_config::Server,
}

#[derive(Parser)]
#[command(
    name = "firemage",
    version,
    about = "Firecracker VM management over HTTPS, Unix sockets, or directly on this host"
)]
pub struct Cli {
    #[arg(short, long, env = "FIREMAGE_CONFIG", global = true)]
    pub config: Option<PathBuf>,
    #[command(flatten)]
    pub client: firemage_config::Client,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
pub enum Command {
    Serve(Box<firemage_config::Server>),
    /// Convert legacy outbound routes while the daemon is stopped.
    MigrateOutbound {
        #[command(flatten)]
        legacy: firemage_config::LegacyOutbound,
        /// Plan against a disposable database copy without changing live definitions.
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        server: Box<firemage_config::Server>,
    },
    /// Check this host for `serve` with the same flags, environment and config file.
    Doctor(Box<Doctor>),
    /// Run VMs on this host without a server: `direct -d DIR <command>`.
    Direct(Box<Direct>),
    /// Build and validate manifests offline, or `apply` one through the server.
    #[command(subcommand)]
    Manifest(crate::manifest::Command),
    Login(Login),
    /// Print only a new session token. Does not save credentials or config.
    Authtoken(Login),
    Logout,
    Whoami,
    #[command(subcommand)]
    Apitoken(ApiToken),
    #[command(subcommand)]
    User(User),
    /// Server configuration file managed over the API.
    #[command(subcommand)]
    Config(ConfigCommand),
    #[command(flatten)]
    Resource(Resource),
}

/// Resources that exist under both a server and `direct`.
#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
pub enum Resource {
    /// Protected outbound SSH, Git signing and HTTPS client credentials.
    #[command(subcommand)]
    Identity(crate::managed_identity::Command),
    /// Preapproved or first-use outbound SSH trust and HTTPS certificate authorities.
    #[command(subcommand)]
    ServerTrust(crate::managed_identity::TrustCommand),
    /// Enrolled host devices, exact VM access grants and optional activity recording.
    #[command(subcommand)]
    Hardware(crate::hardware::Command),
    /// Shared synchronized directories and object storage.
    #[command(subcommand)]
    Mount(crate::mount::Command),
    /// Publish selected guest ports with optional TLS and hostname routing.
    #[command(subcommand)]
    ServiceMap(crate::service_map::Command),
    /// Host-side credentials from named secrets or instance profiles.
    #[command(subcommand)]
    CredentialProvider(crate::credential_provider::Command),
    /// Kernel catalog.
    #[command(subcommand)]
    Kernel(crate::kernel::Command),
    /// Reusable VM input files.
    #[command(subcommand)]
    Asset(crate::asset::Command),
    /// Guest networks with their address pools and host policy.
    #[command(subcommand)]
    Network(crate::network::Command),
    /// Egress policy catalog.
    #[command(subcommand)]
    Egress(crate::egress::Command),
    /// Upstream proxy catalog used by egress policies.
    #[command(subcommand)]
    UpstreamProxy(crate::upstream_proxy::Command),
    /// Write-only vault of named secrets.
    #[command(subcommand)]
    Secret(crate::secret::Command),
    /// Snapshot library.
    #[command(subcommand)]
    Snapshot(crate::snapshot::Command),
    /// VM definitions, lifecycle and per-VM relations.
    #[command(subcommand)]
    Vm(crate::vm::Command),
    /// Recent management actions.
    Activity,
    /// Host summary; `host ca` downloads the egress interception CA, `host image-cache`
    /// shows or prunes the shared OCI layer cache.
    Host {
        #[command(subcommand)]
        command: Option<crate::host::Command>,
    },
}

use super::{ApiToken, ConfigCommand, Direct, Login, User};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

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
    /// Run embedded infrastructure acceptance tests on a disposable host.
    #[cfg(feature = "tests-infra")]
    TestsInfra(firemage_tests_infra::Options),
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
    /// Host summary; `host ca` downloads the egress interception CA.
    Host {
        #[command(subcommand)]
        command: Option<crate::host::Command>,
    },
}

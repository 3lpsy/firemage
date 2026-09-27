use firemage_wire::LogStream;
use std::path::PathBuf;

#[derive(clap::Subcommand)]
#[allow(clippy::large_enum_variant)]
pub enum Command {
    List,
    Get {
        id: String,
    },
    /// Define a VM from `--file SPEC.toml` (a raw spec) or portable flags such as `--name --image
    /// --kernel --network`; `--start` boots it at once.
    Create {
        #[command(flatten)]
        vm: crate::inputs::VmArgs,
        /// Seed input HOST_PATH:GUEST_PATH, with `--file` only.
        #[arg(long)]
        input: Vec<String>,
        /// Replace the VM of that name if one exists, keeping its id, address and runs.
        #[arg(long)]
        replace: bool,
        #[arg(long)]
        start: bool,
        #[arg(long, requires = "start")]
        wait: bool,
        #[arg(long, default_value_t = 900)]
        timeout: u64,
        /// For Jobs: exit with the guest exit code once the run finishes.
        #[arg(long, requires = "wait")]
        exit_code: bool,
        #[command(flatten)]
        flags: super::StartFlags,
    },
    /// Define a VM from a portable configuration document (aliases instead of ids).
    Import {
        #[arg(short, long)]
        file: PathBuf,
        #[arg(long)]
        name: Option<String>,
        /// Replace the VM of that name if one exists, keeping its id, address and runs.
        #[arg(long)]
        replace: bool,
    },
    /// Print a VM as a portable configuration document.
    Export {
        id: String,
    },
    /// Replace a stopped VM definition from TOML.
    Update {
        id: String,
        file: PathBuf,
        #[arg(long)]
        input: Vec<String>,
    },
    Delete {
        id: String,
        #[arg(long)]
        delete_snapshots: bool,
    },
    Duplicate {
        id: String,
        name: String,
    },
    /// Boot the VM; Job VMs accept per-run overrides. Under direct this runs in the
    /// foreground until the VM stops or Ctrl-C.
    Start {
        id: String,
        #[command(flatten)]
        overrides: crate::overrides::StartOverrides,
        /// Block until the VM stops (servers only; direct always runs in the foreground).
        #[arg(long)]
        wait: bool,
        #[arg(long, default_value_t = 900)]
        timeout: u64,
        /// For Jobs: exit with the guest exit code once the run finishes.
        #[arg(long, requires = "wait")]
        exit_code: bool,
        #[command(flatten)]
        flags: super::StartFlags,
    },
    Stop {
        id: String,
    },
    Pause {
        id: String,
    },
    Resume {
        id: String,
    },
    Shutdown {
        id: String,
    },
    Refresh {
        id: String,
    },
    Wait {
        id: String,
        #[arg(long, default_value_t = 900)]
        timeout: u64,
        /// For Jobs: exit with the guest exit code once the run finishes.
        #[arg(long)]
        exit_code: bool,
    },
    Prepare {
        id: String,
    },
    Launch {
        id: String,
    },
    Metadata {
        id: String,
        file: PathBuf,
    },
    /// Forward any Firecracker API operation. Body file uses TOML.
    Api {
        id: String,
        method: String,
        path: String,
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Read a VM log; `--follow` keeps polling until Ctrl-C.
    Logs {
        id: String,
        #[arg(long)]
        stream: Option<LogStream>,
        #[arg(long)]
        run: Option<String>,
        #[arg(long)]
        follow: bool,
    },
    /// Show the resolved Firecracker calls and command line without starting.
    LaunchPlan {
        id: String,
    },
    /// Egress policy binding and effective routes.
    #[command(subcommand)]
    Egress(super::egress::Command),
    /// Save, restore, export and import snapshots of one VM.
    #[command(subcommand)]
    Snapshot(super::snapshot::Command),
    /// Files attached to the guest.
    #[command(subcommand)]
    Attachment(super::attachment::Command),
    /// Run history of a Job VM.
    #[command(subcommand)]
    Run(super::run::Command),
    /// Recorded network activity of a monitored VM.
    #[command(subcommand)]
    Network(super::network::Command),
    /// Files inside a stopped guest disk or a finished run.
    #[command(subcommand)]
    File(super::file::Command),
}

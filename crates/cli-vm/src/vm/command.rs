use firemage_cli_support::overrides;
use firemage_wire::LogStream;
use std::path::PathBuf;

#[derive(clap::Subcommand)]
#[allow(clippy::large_enum_variant)]
pub enum Command {
    /// Connection settings for hardware granted to this VM.
    #[command(subcommand)]
    Hardware(crate::hardware::VmCommand),
    List,
    Get {
        id: String,
    },
    /// Define a VM from `--file SPEC.toml` (a raw spec) or portable flags such as `--name --image
    /// --kernel --network`; `--start` boots it at once.
    Create(super::create::CreateArgs),
    /// Define a VM from a portable configuration document (aliases instead of ids).
    Import {
        #[arg(short, long)]
        file: PathBuf,
        #[arg(long)]
        name: Option<String>,
        /// Replace the VM of that name if one exists, keeping its id, address and runs.
        #[arg(long)]
        replace: bool,
        /// With --replace, rebuild the root disk when the document names a different image;
        /// volumes are kept and root data is lost.
        #[arg(long, requires = "replace")]
        rebuild: bool,
    },
    /// Print a VM as a portable configuration document.
    Export {
        id: String,
    },
    /// Replace VM configuration from TOML; boot-only changes require a stopped VM.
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
    /// Replace a stopped Persistent root disk or Job base; Persistent volumes and
    /// drives, hardware grants and finished runs stay. OCI flags can change the source.
    Rebuild {
        id: String,
        #[arg(long)]
        image: Option<String>,
        #[arg(long)]
        size_mib: Option<u64>,
    },
    /// VM-private volumes.
    #[command(subcommand)]
    Volume(super::volume::Command),
    /// Boot the VM; Job VMs accept per-run overrides. Under direct this runs in the
    /// foreground until the VM stops or Ctrl-C.
    Start {
        id: String,
        #[command(flatten)]
        overrides: overrides::StartOverrides,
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
        /// Read rotated segment N (`serial.log.N`) instead of the live file.
        #[arg(long, conflicts_with_all = ["follow", "full"])]
        segment: Option<u64>,
        /// Write every rotated segment, oldest first, then the live file to stdout.
        #[arg(long, conflicts_with = "follow")]
        full: bool,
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
    /// Set network monitoring now and as the next-run default.
    Monitoring {
        id: String,
        #[arg(value_parser = ["off", "metadata", "pcap"])]
        level: String,
    },
    /// Recorded network activity of a monitored VM.
    #[command(subcommand)]
    Network(super::network::Command),
    /// Published inbound service routes and their recorded traffic.
    #[command(subcommand)]
    Service(super::service::Command),
    /// Files inside a stopped guest disk or a finished run.
    #[command(subcommand)]
    File(super::file::Command),
    /// Interactive PTY in a running VM with `web_terminal` (servers only); exits with its status.
    Shell(super::shell::ShellArgs),
    /// Attach to the main process of a VM with `workload.tty` (servers only), like `podman attach`.
    Attach(super::attach::AttachArgs),
    /// List or kill named shell sessions (servers only).
    #[command(subcommand)]
    Session(super::session::Command),
}

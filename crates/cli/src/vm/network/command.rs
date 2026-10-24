use crate::backend::Backend;
use firemage_wire::{NetworkEventFilter, Verdict};
use std::path::PathBuf;

/// Row filters shared by `events` and `export`; they map one to one onto the route's query.
#[derive(clap::Args, Clone, Default)]
pub struct Filter {
    #[arg(long)]
    pub run: Option<String>,
    /// Comma list of flow, http, tunnel, dns, drop, marker.
    #[arg(long)]
    pub kind: Option<String>,
    /// HTTP requests or WebSocket attempts and connections: http or websocket.
    #[arg(long, value_parser = ["http", "websocket"])]
    pub protocol: Option<String>,
    /// allowed, denied, failed or unknown.
    #[arg(long)]
    pub verdict: Option<String>,
    /// Host, address, path or rule substring.
    #[arg(long)]
    pub q: Option<String>,
    #[arg(long)]
    pub port: Option<u16>,
    /// Milliseconds since the epoch.
    #[arg(long)]
    pub since: Option<i64>,
    #[arg(long)]
    pub until: Option<i64>,
}
impl Filter {
    /// A validated wire filter over an already resolved run id.
    pub fn build(
        self,
        run: Option<String>,
        before: Option<i64>,
        limit: Option<u32>,
    ) -> anyhow::Result<NetworkEventFilter> {
        let filter = NetworkEventFilter {
            run,
            kind: self.kind,
            protocol: self
                .protocol
                .as_deref()
                .map(|value| match value {
                    "http" => Ok(firemage_wire::NetworkProtocol::Http),
                    "websocket" => Ok(firemage_wire::NetworkProtocol::WebSocket),
                    _ => anyhow::bail!("protocol must be http or websocket"),
                })
                .transpose()?,
            verdict: self
                .verdict
                .as_deref()
                .map(Verdict::parse_strict)
                .transpose()?,
            q: self.q,
            port: self.port,
            since: self.since,
            until: self.until,
            before,
            limit,
        };
        filter.validate()?;
        Ok(filter)
    }
}

#[derive(clap::Subcommand)]
pub enum Command {
    /// Recorded flows, proxy requests, tunnels, DNS and drops of a VM, newest first.
    Events {
        id: String,
        #[command(flatten)]
        filter: Filter,
        /// Keyset cursor from a previous page's next_before.
        #[arg(long)]
        before: Option<i64>,
        #[arg(long)]
        limit: Option<u32>,
    },
    /// Totals, caps, live counters and capture state.
    Summary {
        id: String,
        #[arg(long)]
        run: Option<String>,
    },
    /// Administrator: delete recorded events (and pcap) of a finished run or a stopped VM.
    Clear {
        id: String,
        #[arg(long)]
        run: Option<String>,
        #[arg(long)]
        yes: bool,
    },
    /// Save the filtered rows as JSON lines.
    Export {
        id: String,
        #[command(flatten)]
        filter: Filter,
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Save the packet capture of a run or VM.
    Pcap {
        id: String,
        #[arg(long)]
        run: Option<String>,
        #[arg(short, long)]
        output: PathBuf,
    },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::Events {
            id,
            filter,
            before,
            limit,
        } => {
            let vm = crate::resolve::vm(backend, &id).await?;
            let run = crate::resolve::run(backend, &vm, filter.run.as_deref()).await?;
            let filter = filter.build(run, before, limit)?;
            crate::print(&backend.network_events(&vm, &filter).await?)
        }
        Command::Summary { id, run } => {
            let vm = crate::resolve::vm(backend, &id).await?;
            let run = crate::resolve::run(backend, &vm, run.as_deref()).await?;
            crate::print(&backend.network_summary(&vm, run.as_deref()).await?)
        }
        Command::Clear { id, run, yes } => {
            anyhow::ensure!(yes, "clearing network history needs --yes");
            let vm = crate::resolve::vm(backend, &id).await?;
            let run = crate::resolve::run(backend, &vm, run.as_deref()).await?;
            crate::print(&backend.clear_network(&vm, run.as_deref()).await?)
        }
        Command::Export { id, filter, output } => {
            let vm = crate::resolve::vm(backend, &id).await?;
            let run = crate::resolve::run(backend, &vm, filter.run.as_deref()).await?;
            let filter = filter.build(run, None, Some(1000))?;
            let lines = backend.network_export(&vm, filter).await?;
            crate::save_new(&output, lines.as_bytes())
        }
        Command::Pcap { id, run, output } => {
            let vm = crate::resolve::vm(backend, &id).await?;
            let run = crate::resolve::run(backend, &vm, run.as_deref()).await?;
            let size = backend
                .download_network_pcap(&vm, run.as_deref(), &output)
                .await?;
            eprintln!("Saved {size} bytes to {}", output.display());
            Ok(())
        }
    }
}

use crate::backend::Backend;
use firemage_wire::{ensure_asset_id, ensure_name};

#[derive(clap::Subcommand)]
pub enum Command {
    List,
    /// Show a network by name or id.
    Get {
        name: String,
    },
    /// Define a network from `--file` or `--name --subnet --gateway [--policy]`.
    Create {
        #[command(flatten)]
        input: crate::inputs::NetworkArgs,
        /// Update the network of that name if it already exists.
        #[arg(long)]
        replace: bool,
    },
    /// Replace a network definition; anything but a rename requires no attached VM.
    Update {
        /// The network to replace, by name or id (`--name` sets its new name).
        #[arg(id = "network", value_name = "NETWORK")]
        network: String,
        #[command(flatten)]
        input: crate::inputs::NetworkArgs,
    },
    Delete {
        name: String,
    },
    /// Suggest a free guest address and MAC on a network.
    Suggest {
        name: String,
        /// Keep this VM's own reservation out of the way (editing it).
        #[arg(long)]
        vm: Option<String>,
    },
    /// Monitored traffic totals per VM on a network over a window (milliseconds).
    Traffic {
        name: String,
        #[arg(long)]
        since: Option<i64>,
        #[arg(long)]
        until: Option<i64>,
    },
    /// Administrator: delete every recorded network event and idle packet capture.
    ClearEvents {
        #[arg(long)]
        yes: bool,
    },
}

fn ensure_network_ref(name: &str) -> anyhow::Result<()> {
    ensure_name(name).or_else(|_| ensure_asset_id(name))
}
/// The same bounds the traffic route enforces, so both backends answer alike.
pub fn ensure_window(since: Option<i64>, until: Option<i64>) -> anyhow::Result<()> {
    anyhow::ensure!(
        since.is_none_or(|v| v >= 0) && until.is_none_or(|v| v >= 0),
        "since and until must be non-negative milliseconds"
    );
    if let (Some(since), Some(until)) = (since, until) {
        anyhow::ensure!(until >= since, "until must not precede since");
    }
    Ok(())
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List => crate::print(&backend.networks().await?),
        Command::Get { name } => {
            ensure_network_ref(&name)?;
            crate::print(&backend.network(&name).await?)
        }
        Command::Create { input, replace } => {
            let spec = input.spec(None)?;
            if replace {
                crate::print(&crate::upsert::network(backend, spec).await?)
            } else {
                crate::print(&backend.create_network(spec).await?)
            }
        }
        Command::Update { network, input } => {
            ensure_network_ref(&network)?;
            // NETWORK may be an id, so the kept name comes from the stored spec, never from it.
            let current = match input.name.is_some() || input.file.is_some() {
                true => None,
                false => Some(backend.network(&network).await?.spec.name),
            };
            let spec = input.spec(current.as_deref())?;
            crate::print(&backend.update_network(&network, spec).await?)
        }
        Command::Delete { name } => {
            ensure_network_ref(&name)?;
            backend.delete_network(&name).await
        }
        Command::Suggest { name, vm } => {
            ensure_network_ref(&name)?;
            let vm = match vm {
                Some(vm) => Some(crate::resolve::vm(backend, &vm).await?),
                None => None,
            };
            crate::print(&backend.suggest_address(&name, vm.as_deref()).await?)
        }
        Command::Traffic { name, since, until } => {
            ensure_network_ref(&name)?;
            ensure_window(since, until)?;
            crate::print(&backend.network_traffic(&name, since, until).await?)
        }
        Command::ClearEvents { yes } => {
            anyhow::ensure!(yes, "clearing every network event needs --yes");
            crate::print(&backend.clear_network_events().await?)
        }
    }
}

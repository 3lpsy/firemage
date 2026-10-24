use crate::backend::Backend;
use firemage_wire::{HardwareAccess, HardwareEventFilter, HardwareRename};

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Access {
    RawUsb,
    #[value(alias = "ios-device")]
    Usbmuxd,
    Observe,
    Device,
}
impl From<Access> for HardwareAccess {
    fn from(value: Access) -> Self {
        match value {
            Access::RawUsb => Self::RawUsb,
            Access::Usbmuxd => Self::Usbmuxd,
            Access::Observe => Self::Observe,
            Access::Device => Self::Device,
        }
    }
}

#[derive(clap::Subcommand)]
pub enum Command {
    /// Per-method capabilities, authorized enrollments and administrator observations.
    List,
    Get {
        device: String,
    },
    /// Scan configured Bluetooth adapters until the host deadline or Ctrl-C.
    Discover,
    /// Enroll an observation. Direct also accepts a usbmuxd UDID, Bluetooth ADAPTER/ADDRESS, or raw USB usb:VID:PID:SERIAL.
    Enroll {
        observation: String,
        #[arg(long)]
        alias: String,
        #[arg(long)]
        revision: Option<u64>,
    },
    Rename {
        device: String,
        alias: String,
        #[arg(long)]
        revision: u64,
    },
    Delete {
        device: String,
        #[arg(long)]
        revision: u64,
    },
    /// Add or change one grant immediately, retaining other device grants.
    Grant {
        device: String,
        #[arg(long)]
        vm: String,
        #[arg(long, value_enum)]
        access: Access,
    },
    /// Close a VM's access to one device immediately.
    Revoke {
        device: String,
        #[arg(long)]
        vm: String,
    },
    Status {
        #[arg(long)]
        vm: String,
    },
    /// Enable or disable metadata recording immediately.
    Recording {
        #[arg(long)]
        vm: String,
        #[arg(action=clap::ArgAction::Set)]
        enabled: bool,
    },
    Events {
        #[arg(long)]
        vm: Option<String>,
        #[arg(long, requires = "vm")]
        run: Option<String>,
        #[arg(long)]
        device: Option<String>,
        #[arg(long,value_parser=clap::value_parser!(i64).range(1..))]
        before: Option<i64>,
        #[arg(long,value_parser=clap::value_parser!(u32).range(1..=500))]
        limit: Option<u32>,
    },
}

#[derive(clap::Subcommand)]
pub enum VmCommand {
    /// Print guest client settings without changing any process environment.
    Env { vm: String },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List => crate::print(&backend.hardware_inventory().await?),
        Command::Get { device } => crate::print(
            &backend
                .hardware_device(&super::resolve::device(backend, &device).await?)
                .await?,
        ),
        Command::Discover => super::discovery::run(backend).await,
        Command::Enroll {
            observation,
            alias,
            revision,
        } => super::resolve::enroll(backend, &observation, alias, revision).await,
        Command::Rename {
            device,
            alias,
            revision,
        } => crate::print(
            &backend
                .rename_hardware(
                    &super::resolve::device(backend, &device).await?,
                    HardwareRename { revision, alias },
                )
                .await?,
        ),
        Command::Delete { device, revision } => {
            backend
                .delete_hardware(&super::resolve::device(backend, &device).await?, revision)
                .await
        }
        Command::Grant { device, vm, access } => {
            super::grants::grant(backend, &vm, &device, access.into()).await
        }
        Command::Revoke { device, vm } => super::grants::revoke(backend, &vm, &device).await,
        Command::Status { vm } => crate::print(
            &backend
                .vm_hardware(&crate::resolve::vm(backend, &vm).await?)
                .await?,
        ),
        Command::Recording { vm, enabled } => super::grants::recording(backend, &vm, enabled).await,
        Command::Events {
            vm,
            run,
            device,
            before,
            limit,
        } => {
            let vm = match vm {
                Some(vm) => Some(crate::resolve::vm(backend, &vm).await?),
                None => None,
            };
            let run = match (&vm, run) {
                (Some(vm), Some(run)) => crate::resolve::run(backend, vm, Some(&run)).await?,
                _ => None,
            };
            let device = match device {
                Some(device) => Some(super::resolve::device(backend, &device).await?.parse()?),
                None => None,
            };
            crate::print(
                &backend
                    .hardware_events(&HardwareEventFilter {
                        vm: vm.map(|vm| vm.parse()).transpose()?,
                        run: run.map(|run| run.parse()).transpose()?,
                        device,
                        before,
                        limit,
                    })
                    .await?,
            )
        }
    }
}

pub async fn run_vm(command: VmCommand, backend: &Backend) -> anyhow::Result<()> {
    match command {
        VmCommand::Env { vm } => {
            let status = backend
                .vm_hardware(&crate::resolve::vm(backend, &vm).await?)
                .await?;
            for (name, value) in status.endpoints.environment() {
                println!("export {name}='{value}'");
            }
            Ok(())
        }
    }
}

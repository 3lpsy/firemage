use firemage_cli_support::backend::Backend;
use firemage_cli_support::{direct, inputs, print, upsert};

#[derive(clap::Args)]
pub struct CreateArgs {
    #[command(flatten)]
    pub vm: inputs::VmArgs,
    /// Seed input HOST_PATH:GUEST_PATH, with `--file` only.
    #[arg(long)]
    pub input: Vec<String>,
    /// Replace the VM of that name if one exists, keeping its id, address and runs.
    #[arg(long)]
    pub replace: bool,
    #[arg(long)]
    pub start: bool,
    #[arg(long, requires = "start")]
    pub wait: bool,
    #[arg(long, default_value_t = 900)]
    pub timeout: u64,
    /// For Jobs: exit with the guest exit code once the run finishes.
    #[arg(long, requires = "wait")]
    pub exit_code: bool,
    #[command(flatten)]
    pub flags: super::StartFlags,
}

/// `vm create`: defines the VM, and with `--start` boots it.
pub async fn create(args: CreateArgs, backend: &Backend) -> anyhow::Result<()> {
    let CreateArgs {
        vm,
        input,
        replace,
        start,
        wait,
        timeout,
        exit_code,
        flags,
    } = args;
    // The flags define the VM itself; per-run overrides belong to `vm start`.
    anyhow::ensure!(start || flags.is_empty(), "outputs require --start");
    anyhow::ensure!(
        input.is_empty() || vm.file.is_some(),
        "--input applies to --file specs"
    );
    let vm = match (vm.file.clone(), vm.is_by_fields()) {
        // A raw spec is defined as is; ids inside it are the caller's business.
        (Some(file), false) => {
            anyhow::ensure!(!replace, "--replace applies to VMs defined by name");
            let spec = super::spec::spec(&file, input)?;
            if let Some(direct) = backend.direct().filter(|_| start) {
                let scope = firemage_doctor::Scope::from_specs([&spec]);
                direct::ensure_preflight(direct.engine.config(), &scope)?;
            }
            backend.define(spec).await?
        }
        _ => {
            let toml = vm.document()?;
            if let Some(direct) = backend.direct().filter(|_| start) {
                let doc = firemage_runtime::parse_vm_config(&toml)?;
                let scope = firemage_doctor::Scope::from_specs([&doc.vm]);
                direct::ensure_preflight(direct.engine.config(), &scope)?;
            }
            if replace {
                upsert::vm_document(backend, toml, None, false).await?
            } else {
                backend.import_vm(toml, None).await?
            }
        }
    };
    if backend.direct().is_some() {
        warn_direct_tty(&vm.spec);
    }
    if !start {
        return print(&vm);
    }
    eprintln!("VM {}", vm.id);
    super::start::start(backend, &vm.id, None, &flags, wait, timeout, exit_code).await
}

// Direct mode has no server to attach through; a redrawing program also garbles the echo.
fn warn_direct_tty(spec: &firemage_wire::VmSpec) {
    let Some(main) = firemage_wire::main_config(spec) else {
        return;
    };
    let echo = if main.serial {
        "the foreground echo shows its raw terminal output"
    } else {
        "the foreground echo stays empty because tty_serial is off"
    };
    eprintln!(
        "warning: workload.tty is only useful with a server; direct mode cannot attach, and {echo}"
    );
}

use crate::backend::{Backend, DirectBackend};
use firemage_engine::Scope;
use firemage_manifest::Output;
use firemage_wire::{LogStream, Run, RunOverrides, Vm, VmAction, VmSpec, VmState};
use std::{io::Write, path::PathBuf, time::Duration};

const ACTIVE: &[&str] = &["starting", "running", "paused", "ready", "unknown"];

/// Result of one foreground run; `exit` ends the process with the mirrored code.
pub struct RunOutcome {
    pub exit_code: i32,
    pub vm: Vm,
    pub run: Option<Run>,
    pub outputs: Option<PathBuf>,
    /// Recorded rows and denied packets when monitoring was on.
    pub network: Option<(u64, u64)>,
}
impl RunOutcome {
    /// The process exit code for a finished VM: a stopped Job's own code (255 when it wrote
    /// none), 0 for a halted Persistent VM, 1 otherwise, 130 when interrupted.
    pub fn code(run: Option<&Run>, state: VmState, interrupted: bool) -> i32 {
        if interrupted {
            return 130;
        }
        match (run, state) {
            (Some(run), VmState::Stopped) => run.exit_code.unwrap_or_else(|| {
                eprintln!("guest wrote no exit code");
                255
            }),
            (_, VmState::Stopped) => 0,
            _ => 1,
        }
    }
    /// One JSON summary line on stderr.
    pub fn report(&self) {
        let mut summary = serde_json::json!({
            "vm": self.vm.id, "name": self.vm.spec.name, "state": self.vm.state,
            "run": self.run.as_ref().map(|run| run.number), "exit_code": self.exit_code,
            "outputs": self.outputs,
        });
        if let Some((rows, denied)) = self.network {
            summary["network_rows"] = rows.into();
            summary["denied"] = denied.into();
        }
        eprintln!("{summary}");
    }
    pub fn exit(self) -> ! {
        self.report();
        std::process::exit(self.exit_code)
    }
}

/// Serial console echo: polls the latest log window and writes new bytes to stdout.
struct SerialTail {
    offset: u64,
}
impl SerialTail {
    async fn pump(&mut self, direct: &DirectBackend, id: &str) {
        let Ok(page) = direct
            .runtime()
            .read_log(
                &direct.owner,
                id,
                None,
                Some(LogStream::Serial),
                Some(self.offset),
            )
            .await
        else {
            return;
        };
        if page.reset {
            self.offset = 0;
            return;
        }
        self.offset = page.offset;
        use base64::Engine;
        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&page.base64)
            && !bytes.is_empty()
        {
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(&bytes);
            let _ = out.flush();
        }
    }
}

/// Starts one VM and stays in the foreground until it stops or Ctrl-C. Preflight fails
/// first; other VMs must be idle. Ctrl-C stops the VM cleanly and yields exit code 130.
pub async fn run_vm(
    backend: &Backend,
    id: &str,
    overrides: Option<RunOverrides>,
    outputs: &[Output],
    quiet: bool,
) -> anyhow::Result<RunOutcome> {
    let direct = backend.direct().expect("direct backend");
    let runtime = direct.runtime();
    let owner = direct.owner.as_str();
    let row = firemage_queries::vm(&runtime.db, owner, id).await?;
    let spec: VmSpec = serde_json::from_str(&row.spec)?;
    // Preflight sees the effective spec so `--monitor` is checked before anything starts.
    let effective = match &overrides {
        Some(overrides) => overrides.apply(&spec)?,
        None => spec.clone(),
    };
    super::check::ensure(direct.engine.config(), &Scope::from_specs([&effective]))?;
    direct.engine.refresh_all().await;
    for other in firemage_queries::vms(&runtime.db, None).await? {
        anyhow::ensure!(
            other.id == id || !ACTIVE.contains(&other.state.as_str()),
            "VM {} ({}) is still {}; run `vm stop {}` first",
            other.name,
            other.id,
            other.state,
            other.id
        );
    }
    let is_job = spec.kind().is_job();
    // A Persistent serial log is appended across boots; start after what is already there.
    let mut tail = SerialTail { offset: 0 };
    if !is_job
        && let Ok(page) = runtime
            .read_log(owner, id, None, Some(LogStream::Serial), None)
            .await
    {
        tail.offset = page.offset;
    }
    // The handler is armed before the start so a signal during a long pull or seed build
    // is deferred until the start settles, never killing the process mid-write.
    let mut signal = Box::pin(firemage_engine::shutdown_signal());
    let mut interrupted = false;
    let mut start = tokio::spawn({
        let (runtime, owner, id) = (runtime.clone(), owner.to_owned(), id.to_owned());
        async move {
            runtime
                .action(&owner, &id, VmAction::Start { overrides })
                .await
        }
    });
    let started = tokio::select! {
        result = &mut start => result?,
        _ = &mut signal => {
            interrupted = true;
            eprintln!("interrupted; waiting for the start to settle ...");
            start.await?
        }
    };
    started?;
    direct.record("vm.start", id).await?;
    let mut ticks = 0u32;
    loop {
        if !interrupted {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(200)) => {}
                _ = &mut signal => { interrupted = true; }
            }
        }
        if !quiet {
            tail.pump(direct, id).await;
        }
        if interrupted {
            eprintln!("stopping {} ...", spec.name);
            // The refresh and stop run outside the select so a second signal cannot cut them.
            runtime.action(owner, id, VmAction::Stop).await?;
            direct.record("vm.stop", id).await?;
            break;
        }
        ticks += 1;
        if ticks.is_multiple_of(5) {
            direct.engine.refresh_all().await;
            let current = firemage_queries::vm(&runtime.db, owner, id).await?;
            if matches!(current.state.as_str(), "stopped" | "failed") {
                break;
            }
        }
    }
    if !quiet {
        tail.pump(direct, id).await;
    }
    finish(backend, id, is_job, outputs, interrupted).await
}

async fn finish(
    backend: &Backend,
    id: &str,
    is_job: bool,
    outputs: &[Output],
    interrupted: bool,
) -> anyhow::Result<RunOutcome> {
    let direct = backend.direct().expect("direct backend");
    let runtime = direct.runtime();
    let vm = firemage_runtime::view(firemage_queries::vm(&runtime.db, &direct.owner, id).await?)?;
    let run = if is_job {
        runtime
            .runs(&direct.owner, id)
            .await?
            .runs
            .into_iter()
            .next()
    } else {
        None
    };
    if vm.state == VmState::Failed {
        eprintln!("VM failed: {}", vm.error.clone().unwrap_or_default());
        if let Ok(page) = runtime
            .read_log(&direct.owner, id, None, Some(LogStream::Firecracker), None)
            .await
            && !page.stderr.is_empty()
        {
            eprintln!("{}", page.stderr);
        }
    }
    let mut exit_code = RunOutcome::code(run.as_ref(), vm.state, interrupted);
    // An interrupted run keeps 130: no output collection can turn it into 1.
    let outputs = if vm.state == VmState::Stopped && !interrupted {
        let base = direct.engine.config().data_dir().join("outputs");
        match crate::outputs::collect(backend, &vm, run.as_ref(), outputs, &base).await {
            Ok(path) => path,
            Err(error) => {
                eprintln!("outputs: {error:#}");
                exit_code = 1;
                None
            }
        }
    } else {
        None
    };
    let network = match runtime
        .network_summary(&direct.owner, id, run.as_ref().map(|run| run.id.as_str()))
        .await
    {
        Ok(summary) if summary.enabled => Some((summary.rows, summary.denied_packets)),
        _ => None,
    };
    Ok(RunOutcome {
        exit_code,
        vm,
        run,
        outputs,
        network,
    })
}

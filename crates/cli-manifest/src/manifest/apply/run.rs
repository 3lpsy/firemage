use super::ApplyOptions;
use firemage_cli_support::backend::Backend;
use firemage_cli_support::direct::RunOutcome;
use firemage_cli_support::job_follow;
use firemage_cli_support::tail::LogTail;
use firemage_wire::{LogStream, ManifestVm, Vm, VmAction, VmState};
use std::time::{Duration, Instant};

/// Starts one applied VM over the API and follows it: echoes its serial console until it
/// stops (or Ctrl-C stops it), then mirrors the exit code and fetches the declared outputs.
pub async fn follow(
    backend: &Backend,
    id: &str,
    vm: &ManifestVm,
    options: &ApplyOptions,
) -> anyhow::Result<RunOutcome> {
    let is_job = vm.config.vm.kind().is_job();
    // The serial echo is best effort: a read error never ends the run.
    let mut tail = LogTail::new(Some(LogStream::Serial), None);
    if !is_job {
        tail.skip_existing(backend, id).await;
    }
    let overrides = vm.overrides.clone();
    // The handler is armed before the start, as under direct: Ctrl-C during a long start is
    // deferred until it settles and then stops the VM instead of leaving it running.
    let mut signal = Box::pin(firemage_engine::shutdown_signal());
    let mut interrupted = false;
    let mut start = Box::pin(backend.action(id, VmAction::Start { overrides }));
    let started = tokio::select! {
        result = &mut start => result?,
        _ = &mut signal => {
            interrupted = true;
            eprintln!("interrupted; waiting for the start to settle ...");
            start.await?
        }
    };
    let run_id = job_follow::started_run(&started)?;
    if run_id.is_some() {
        tail = LogTail::new(Some(LogStream::Serial), run_id.as_deref());
    }
    let deadline = Instant::now() + Duration::from_secs(options.timeout);
    let current = loop {
        if !interrupted {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                _ = &mut signal => { interrupted = true; }
            }
        }
        if !options.quiet {
            let _ = tail.pump(backend, id).await;
        }
        if interrupted {
            eprintln!("stopping {} ...", vm.config.vm.name);
            let mut stopped = backend
                .action(id, job_follow::stop_action(run_id.as_deref()))
                .await?;
            job_follow::observe(backend, &mut stopped, run_id.as_deref()).await?;
            break stopped;
        }
        let mut current = backend.action(id, VmAction::Refresh).await?;
        job_follow::observe(backend, &mut current, run_id.as_deref()).await?;
        if matches!(current.state, VmState::Stopped | VmState::Failed) {
            break current;
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "timed out waiting for VM {id}; it keeps running on the server"
        );
    };
    if !options.quiet {
        let _ = tail.pump(backend, id).await;
    }
    finish(
        backend,
        current,
        run_id.as_deref(),
        vm,
        &options.output_dir,
        interrupted,
    )
    .await
}

async fn finish(
    backend: &Backend,
    mut vm: Vm,
    run_id: Option<&str>,
    entry: &ManifestVm,
    output_dir: &std::path::Path,
    interrupted: bool,
) -> anyhow::Result<RunOutcome> {
    let run = job_follow::observe(backend, &mut vm, run_id).await?;
    if vm.state == VmState::Failed {
        eprintln!("VM failed: {}", vm.error.clone().unwrap_or_default());
    }
    let mut exit_code = RunOutcome::code(run.as_ref(), vm.state, interrupted);
    // An interrupted run keeps 130: no output collection can turn it into 1.
    let outputs = if vm.state == VmState::Stopped && !interrupted {
        match firemage_cli_support::outputs::collect(
            backend,
            &vm,
            run.as_ref(),
            &entry.outputs,
            output_dir,
        )
        .await
        {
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
    Ok(RunOutcome {
        exit_code,
        vm,
        run,
        outputs,
        network: None,
    })
}

#[cfg(test)]
mod tests;

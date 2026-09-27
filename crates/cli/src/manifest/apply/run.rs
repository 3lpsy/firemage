use super::ApplyOptions;
use crate::{backend::Backend, direct::RunOutcome};
use firemage_wire::{LogStream, ManifestVm, Vm, VmAction, VmState};
use std::{
    io::Write,
    time::{Duration, Instant},
};

/// Starts one applied VM over the API and follows it: echoes its serial console until it
/// stops (or Ctrl-C stops it), then mirrors the exit code and fetches the declared outputs.
pub async fn follow(
    backend: &Backend,
    id: &str,
    vm: &ManifestVm,
    options: &ApplyOptions,
) -> anyhow::Result<RunOutcome> {
    let is_job = vm.config.vm.kind().is_job();
    let mut offset = 0;
    // A Persistent serial log is appended across boots; start after what is already there.
    if !is_job
        && let Ok(page) = backend
            .read_log(id, None, Some(LogStream::Serial), None)
            .await
    {
        offset = page.offset;
    }
    let overrides = vm.overrides.clone();
    // The handler is armed before the start, as under direct: Ctrl-C during a long start is
    // deferred until it settles and then stops the VM instead of leaving it running.
    let mut signal = Box::pin(firemage_engine::shutdown_signal());
    let mut interrupted = false;
    let mut start = Box::pin(backend.action(id, VmAction::Start { overrides }));
    tokio::select! {
        result = &mut start => { result?; }
        _ = &mut signal => {
            interrupted = true;
            eprintln!("interrupted; waiting for the start to settle ...");
            start.await?;
        }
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
            offset = pump(backend, id, offset).await;
        }
        if interrupted {
            eprintln!("stopping {} ...", vm.config.vm.name);
            break backend.action(id, VmAction::Stop).await?;
        }
        let current = backend.action(id, VmAction::Refresh).await?;
        if matches!(current.state, VmState::Stopped | VmState::Failed) {
            break current;
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "timed out waiting for VM {id}; it keeps running on the server"
        );
    };
    if !options.quiet {
        pump(backend, id, offset).await;
    }
    finish(
        backend,
        current,
        is_job,
        vm,
        &options.output_dir,
        interrupted,
    )
    .await
}

/// Prints the serial text after `offset`; a rotated log restarts from the beginning.
async fn pump(backend: &Backend, id: &str, offset: u64) -> u64 {
    match backend
        .read_log(id, None, Some(LogStream::Serial), Some(offset))
        .await
    {
        Ok(page) if page.reset => 0,
        Ok(page) => {
            if !page.text.is_empty() {
                let mut out = std::io::stdout().lock();
                let _ = out.write_all(page.text.as_bytes());
                let _ = out.flush();
            }
            page.offset
        }
        Err(_) => offset,
    }
}

async fn finish(
    backend: &Backend,
    vm: Vm,
    is_job: bool,
    entry: &ManifestVm,
    output_dir: &std::path::Path,
    interrupted: bool,
) -> anyhow::Result<RunOutcome> {
    let run = if is_job {
        backend.runs(&vm.id).await?.runs.into_iter().next()
    } else {
        None
    };
    if vm.state == VmState::Failed {
        eprintln!("VM failed: {}", vm.error.clone().unwrap_or_default());
    }
    let mut exit_code = RunOutcome::code(run.as_ref(), vm.state, interrupted);
    // An interrupted run keeps 130: no output collection can turn it into 1.
    let outputs = if vm.state == VmState::Stopped && !interrupted {
        match crate::outputs::collect(backend, &vm, run.as_ref(), &entry.outputs, output_dir).await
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

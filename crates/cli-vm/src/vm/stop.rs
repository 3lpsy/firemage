use firemage_cli_support::backend::Backend;
use firemage_cli_support::{print, resolve};
use firemage_wire::{VmAction, VmStopPhase};

pub async fn stop(backend: &Backend, reference: &str) -> anyhow::Result<()> {
    let id = resolve::vm(backend, reference).await?;
    eprintln!("Stopping VM {reference}…");
    let progress = async {
        let mut last_phase = None;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            if let Ok(Ok(vm)) =
                tokio::time::timeout(std::time::Duration::from_secs(1), backend.vm(&id)).await
                && let Some(operation) = vm.stop_operation
                && last_phase.as_ref() != Some(&operation.phase)
            {
                eprintln!(
                    "{}",
                    match operation.phase {
                        VmStopPhase::Queued => "Waiting for the current operation…",
                        VmStopPhase::SyncingMounts => "Finishing mount synchronization…",
                        VmStopPhase::StoppingProcess => "Waiting for the VM process to exit…",
                        VmStopPhase::CleaningUp => "Releasing VM resources…",
                    }
                );
                last_phase = Some(operation.phase);
            }
        }
    };
    tokio::select! {
        result = backend.action(&id, VmAction::Stop) => print(&result?),
        () = progress => unreachable!("progress continues until stop completes"),
    }
}

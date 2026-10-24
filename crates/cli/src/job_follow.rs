use crate::backend::Backend;
use firemage_wire::{Run, RunState, Vm, VmAction, VmState};

/// An older server cannot safely identify the run it started; never guess from latest.
pub fn started_run(vm: &Vm) -> anyhow::Result<Option<String>> {
    if !vm.spec.kind().is_job() {
        return Ok(None);
    }
    let id = vm.started_run_id.as_deref().ok_or_else(|| {
        anyhow::anyhow!(
            "server did not identify the started Job run; upgrade the server before following jobs"
        )
    })?;
    firemage_wire::ensure_asset_id(id)?;
    Ok(Some(id.to_owned()))
}

pub fn stop_action(run: Option<&str>) -> VmAction {
    match run {
        Some(run_id) => VmAction::StopRun {
            run_id: run_id.into(),
        },
        None => VmAction::Stop,
    }
}

/// A later VM execution must not overwrite the followed run's state or error.
pub async fn observe(
    backend: &Backend,
    vm: &mut Vm,
    id: Option<&str>,
) -> anyhow::Result<Option<Run>> {
    let Some(id) = id else { return Ok(None) };
    firemage_wire::ensure_asset_id(id)?;
    let run = backend.run(&vm.id, id).await?;
    vm.state = match run.state {
        RunState::Starting => VmState::Starting,
        RunState::Running => VmState::Running,
        RunState::Paused => VmState::Paused,
        RunState::Stopping => VmState::Stopping,
        RunState::Stopped => VmState::Stopped,
        RunState::Failed => VmState::Failed,
        RunState::Unknown => VmState::Unknown,
    };
    vm.error = run.error.clone();
    Ok(Some(run))
}

#[cfg(test)]
#[path = "tests/job_follow_tests.rs"]
pub(crate) mod tests;

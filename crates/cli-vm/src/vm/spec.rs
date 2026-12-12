use firemage_cli_support::{backend, direct, job_follow, print, toml_file};
use firemage_client::Client;
use firemage_wire::{VmAction, VmSpec, VmState};
use serde_json::Value;

/// With --exit-code, follows the Job run current at entry, even if a later run starts.
pub async fn wait(
    client: &Client,
    id: &str,
    timeout: u64,
    exit_code: bool,
) -> anyhow::Result<Value> {
    finish_wait(
        wait_result(client, id, timeout, exit_code, None).await?,
        exit_code,
    )
}

pub(super) async fn wait_started(
    client: &Client,
    vm: &firemage_wire::Vm,
    timeout: u64,
    exit_code: bool,
) -> anyhow::Result<Value> {
    finish_wait(
        wait_result(client, &vm.id, timeout, exit_code, Some(vm)).await?,
        exit_code,
    )
}

fn finish_wait(
    (vm, run): (firemage_wire::Vm, Option<firemage_wire::Run>),
    exit_code: bool,
) -> anyhow::Result<Value> {
    if exit_code && let Some(run) = run {
        print(&run)?;
        std::process::exit(direct::RunOutcome::code(Some(&run), vm.state, false));
    }
    Ok(serde_json::to_value(vm)?)
}

pub(super) async fn wait_result(
    client: &Client,
    id: &str,
    timeout: u64,
    exit_code: bool,
    started: Option<&firemage_wire::Vm>,
) -> anyhow::Result<(firemage_wire::Vm, Option<firemage_wire::Run>)> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout);
    let initial = match started {
        Some(vm) => vm.clone(),
        None => {
            client
                .get::<firemage_wire::Vm>(&format!("/v1/vms/{id}"))
                .await?
        }
    };
    let run_id = if started.is_some() {
        job_follow::started_run(&initial)?
    } else if exit_code && initial.spec.kind().is_job() {
        let runs: firemage_wire::RunList = client.get(&format!("/v1/vms/{id}/runs")).await?;
        Some(
            runs.runs
                .into_iter()
                .next()
                .ok_or_else(|| anyhow::anyhow!("no runs yet"))?
                .id,
        )
    } else {
        None
    };
    loop {
        let mut vm: firemage_wire::Vm = client
            .post(&format!("/v1/vms/{id}/actions"), &VmAction::Refresh)
            .await?;
        let run = job_follow::observe(
            &backend::Backend::Remote(client.clone()),
            &mut vm,
            run_id.as_deref(),
        )
        .await?;
        if vm.state == VmState::Failed && !exit_code {
            anyhow::bail!("VM failed: {}", vm.error.unwrap_or_default());
        }
        if matches!(vm.state, VmState::Stopped | VmState::Failed) && run.is_some() {
            return Ok((vm, run));
        }
        if vm.state == VmState::Stopped {
            return Ok((vm, None));
        }
        anyhow::ensure!(
            vm.state != VmState::Failed,
            "VM failed: {}",
            vm.error.unwrap_or_default()
        );
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "timed out waiting for VM {id}; VM remains registered"
        );
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

/// A VM spec from TOML plus `--input HOST:GUEST` boot files (4 MiB each).
pub fn spec(file: &std::path::Path, inputs: Vec<String>) -> anyhow::Result<VmSpec> {
    use base64::Engine;
    let mut spec: VmSpec = toml_file(file)?;
    for input in inputs {
        let (host, guest) = input
            .rsplit_once(':')
            .ok_or_else(|| anyhow::anyhow!("input must be HOST_PATH:GUEST_PATH"))?;
        let (path, destination) = if let Some(relative) = guest.strip_prefix('/') {
            firemage_wire::ensure_guest_path(relative)?;
            (
                format!("uploads/{}", spec.files.len()),
                Some(guest.to_owned()),
            )
        } else {
            firemage_wire::ensure_guest_path(guest)?;
            (guest.to_owned(), None)
        };
        anyhow::ensure!(
            std::fs::metadata(host)?.len() <= 4 * 1024 * 1024,
            "boot file exceeds 4 MiB"
        );
        spec.files.push(firemage_wire::BootFile {
            path,
            content: base64::engine::general_purpose::STANDARD.encode(std::fs::read(host)?),
            encoding: firemage_wire::FileEncoding::Base64,
            destination,
            uid: 0,
            gid: 0,
            mode: 0o644,
        });
    }
    spec.validate()?;
    Ok(spec)
}

#[cfg(test)]
mod tests;

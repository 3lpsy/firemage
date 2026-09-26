use firemage_client::Client;
use firemage_wire::{VmAction, VmSpec, VmState};
use serde_json::Value;

/// Polls until the VM stops; with `exit_code` a Job's latest run is printed and the process
/// exits with the guest exit code (255 when the guest never recorded one).
pub async fn wait(
    client: &Client,
    id: &str,
    timeout: u64,
    exit_code: bool,
) -> anyhow::Result<Value> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout);
    loop {
        let vm: firemage_wire::Vm = client
            .post(&format!("/v1/vms/{id}/actions"), &VmAction::Refresh)
            .await?;
        if vm.state == VmState::Stopped {
            if exit_code && vm.spec.kind().is_job() {
                let runs: firemage_wire::RunList =
                    client.get(&format!("/v1/vms/{id}/runs")).await?;
                let run = runs
                    .runs
                    .into_iter()
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("no runs yet"))?;
                crate::print(&run)?;
                std::process::exit(run.exit_code.unwrap_or(255));
            }
            return Ok(serde_json::to_value(vm)?);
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
    let mut spec: VmSpec = crate::toml_file(file)?;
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

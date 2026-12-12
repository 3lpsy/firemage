use firemage_cli_support::backend::Backend;
use firemage_cli_support::{print, resolve};
use firemage_wire::{HardwareAccess, HardwareGrant, HardwareUpdate};

pub async fn grant(
    backend: &Backend,
    vm: &str,
    device: &str,
    access: HardwareAccess,
) -> anyhow::Result<()> {
    let vm = resolve::vm(backend, vm).await?;
    let device: uuid::Uuid = super::resolve::device(backend, device).await?.parse()?;
    let mut current = backend.vm_hardware(&vm).await?;
    if let Some(grant) = current
        .desired
        .grants
        .iter_mut()
        .find(|grant| grant.device == device)
    {
        grant.access = access;
    } else {
        current.desired.grants.push(HardwareGrant {
            id: uuid::Uuid::new_v4(),
            device,
            access,
        });
    }
    if access == HardwareAccess::Usbmuxd {
        eprintln!(
            "usbmuxd access permits device control and pairing credential reads. Revocation cannot erase credentials already copied by the guest."
        );
    }
    print(
        &backend
            .update_hardware(
                &vm,
                HardwareUpdate {
                    revision: current.revision,
                    desired: current.desired,
                },
            )
            .await?,
    )
}

pub async fn revoke(backend: &Backend, vm: &str, device: &str) -> anyhow::Result<()> {
    let vm = resolve::vm(backend, vm).await?;
    let device: uuid::Uuid = super::resolve::device(backend, device).await?.parse()?;
    let mut current = backend.vm_hardware(&vm).await?;
    anyhow::ensure!(
        current
            .desired
            .grants
            .iter()
            .any(|grant| grant.device == device),
        "device is not granted to this VM"
    );
    current
        .desired
        .grants
        .retain(|grant| grant.device != device);
    print(
        &backend
            .update_hardware(
                &vm,
                HardwareUpdate {
                    revision: current.revision,
                    desired: current.desired,
                },
            )
            .await?,
    )
}

pub async fn recording(backend: &Backend, vm: &str, enabled: bool) -> anyhow::Result<()> {
    let vm = resolve::vm(backend, vm).await?;
    let mut current = backend.vm_hardware(&vm).await?;
    current.desired.recording = enabled;
    print(
        &backend
            .update_hardware(
                &vm,
                HardwareUpdate {
                    revision: current.revision,
                    desired: current.desired,
                },
            )
            .await?,
    )
}

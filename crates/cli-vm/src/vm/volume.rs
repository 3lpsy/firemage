use anyhow::Context;
use firemage_cli_support::backend::Backend;
use firemage_cli_support::{print, resolve};
use firemage_wire::Asset;

#[derive(clap::Subcommand)]
pub enum Command {
    /// List declared volumes with each disk's capacity and host allocation.
    List { id: String },
    /// Delete a stopped VM's volume disk; its next start recreates the volume empty.
    Delete { id: String, name: String },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List { id } => print(&backend.volumes(&resolve::vm(backend, &id).await?).await?),
        Command::Delete { id, name } => {
            firemage_wire::ensure_volume_name(&name)?;
            let id = resolve::vm(backend, &id).await?;
            backend.delete_volume(&id, &name).await
        }
    }
}

/// `vm rebuild`, guarded by the revision of the spec it read.
pub async fn rebuild(
    backend: &Backend,
    id: &str,
    image: Option<String>,
    size_mib: Option<u64>,
) -> anyhow::Result<()> {
    let id = resolve::vm(backend, id).await?;
    let vm = backend.vm(&id).await?;
    let rootfs = rebuilt_rootfs(vm.spec.rootfs.as_ref(), image, size_mib)?;
    let revision = Some(vm.spec_revision.as_str()).filter(|revision| !revision.is_empty());
    print(&backend.rebuild_vm(&id, rootfs, revision).await?)
}

/// The OCI rootfs `--image` and `--size-mib` ask for, keeping the current registry access;
/// `None` rebuilds from the stored rootfs.
pub(super) fn rebuilt_rootfs(
    current: Option<&Asset>,
    image: Option<String>,
    size_mib: Option<u64>,
) -> anyhow::Result<Option<Asset>> {
    if image.is_none() && size_mib.is_none() {
        return Ok(None);
    }
    let (current_image, current_size, registry, connection) = match current {
        Some(Asset::Oci {
            image,
            size_mib,
            registry,
            connection,
        }) => (
            Some(image.clone()),
            Some(*size_mib),
            registry.clone(),
            connection.clone(),
        ),
        _ => (None, None, None, None),
    };
    let image = image
        .or(current_image)
        .context("--size-mib changes an OCI rootfs; pass --image for this VM")?;
    let mut rootfs: Asset =
        serde_json::from_value(serde_json::json!({"kind": "oci", "image": image}))?;
    if let Asset::Oci {
        size_mib: size,
        registry: access,
        connection: route,
        ..
    } = &mut rootfs
    {
        *size = size_mib.or(current_size).unwrap_or(*size);
        *access = registry;
        *route = connection;
    }
    Ok(Some(rootfs))
}

#[cfg(test)]
mod tests;

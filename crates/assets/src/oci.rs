use anyhow::Context;
use std::{io::Write, os::unix::fs::OpenOptionsExt, path::Path};

pub(crate) async fn oci(
    image: &str,
    size_mib: u64,
    destination: &Path,
    registry: &crate::RegistryOptions,
    command_override: Option<&[String]>,
) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        (16..=firemage_wire::MAX_OCI_DISK_MIB).contains(&size_mib),
        "OCI disk size must be 16-65536 MiB"
    );
    let parent = destination
        .parent()
        .context("OCI disk needs a parent directory")?;
    let image = firemage_oci::unpack(
        image,
        parent,
        registry,
        size_mib * 1024 * 1024,
        command_override,
    )
    .await?;
    let destination = destination.to_owned();
    let runtime = tokio::runtime::Handle::current();
    // Metadata walks and temporary-tree deletion stay off the async executor, including on error.
    tokio::task::spawn_blocking(move || {
        prepare_image(&image)?;
        runtime.block_on(crate::ext4(
            image.rootfs(),
            &destination,
            size_mib,
            "rootfs",
        ))
    })
    .await
    .context("OCI disk preparation worker failed")?
}

fn prepare_image(image: &firemage_oci::Image) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        image.has_file("/bin/sh")?,
        "OCI simple path requires /bin/sh, mount and reboot; supply a bootable rootfs for minimal images"
    );
    let process = image.process();
    anyhow::ensure!(
        process["user"]["uid"].as_u64() == Some(0)
            && process["user"]["gid"].as_u64() == Some(0)
            && process["user"]["username"]
                .as_str()
                .is_none_or(|name| name.is_empty() || name == "root"),
        "OCI non-root USER requires a BYO init"
    );
    let init = crate::oci_init::init(process)?;
    let mut init_file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o755)
        .open(image.rootfs().join("firemage-init"))
        .context("OCI image reserves /firemage-init")?;
    init_file.write_all(init.as_bytes())?;
    init_file.sync_all()?;
    drop(init_file);
    image.finalize()
}

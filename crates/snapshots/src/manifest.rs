use firemage_wire::{IsolationMode, SnapshotManifest};
use std::collections::BTreeSet;

pub fn validate_manifest(manifest: &SnapshotManifest, limit: u64) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(manifest.version == 1, "unsupported snapshot bundle version");
    firemage_wire::ensure_name(&manifest.source_vm_name)?;
    firemage_errors::ensure_valid!(
        matches!(manifest.architecture.as_str(), "x86_64" | "aarch64"),
        "unsupported snapshot architecture"
    );
    firemage_errors::ensure_valid!(
        !manifest.firecracker_version.is_empty()
            && manifest.firecracker_version.len() <= 64
            && manifest
                .firecracker_version
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".+-".contains(&c)),
        "invalid Firecracker version"
    );
    manifest.spec.validate()?;
    firemage_errors::ensure_valid!(
        manifest.spec.security.mode == IsolationMode::Jailed && manifest.spec.socket.is_none(),
        "portable snapshots require a managed jailed VM"
    );
    let mut required: BTreeSet<String> = ["state.bin", "memory.bin", "kernel", "rootfs.ext4"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    if manifest.spec.initrd.is_some() {
        required.insert("initrd".into());
    }
    required.extend(
        manifest
            .spec
            .drives
            .iter()
            .map(|d| format!("drive-{}.img", d.id)),
    );
    firemage_errors::ensure_valid!(
        required
            .iter()
            .all(|name| manifest.files.contains_key(name)),
        "snapshot bundle is missing required VM files"
    );
    required.extend([
        "seed.ext4".into(),
        "oci-init-version".into(),
        "guest-boot.json".into(),
        "rootfs-generation".into(),
        "egress-bootstrap".into(),
        "mounts-frozen".into(),
    ]);
    firemage_errors::ensure_valid!(
        manifest.files.keys().all(|name| required.contains(name)),
        "snapshot bundle contains unexpected files"
    );
    firemage_errors::ensure_valid!(
        manifest.files["state.bin"].size_bytes <= 64 * 1024 * 1024,
        "snapshot state exceeds 64 MiB"
    );
    firemage_errors::ensure_valid!(
        manifest.files["kernel"].size_bytes <= 128 * 1024 * 1024,
        "snapshot kernel exceeds 128 MiB"
    );
    firemage_errors::ensure_valid!(
        manifest.files["memory.bin"].size_bytes
            == u64::from(manifest.spec.memory_mib) * 1024 * 1024,
        "snapshot memory size does not match VM memory"
    );
    let mut total = 0u64;
    for file in manifest.files.values() {
        firemage_errors::ensure_valid!(
            file.sha256.len() == 64 && file.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid snapshot file hash"
        );
        total = total
            .checked_add(file.size_bytes)
            .ok_or_else(|| firemage_errors::invalid!("snapshot size overflow"))?;
        firemage_errors::ensure_valid!(
            total <= limit,
            "expanded snapshot exceeds configured size limit"
        );
    }
    match (
        &manifest.spec.network,
        &manifest.network,
        &manifest.gateway_mac,
    ) {
        (None, None, None) => (),
        (Some(attachment), Some(network), Some(mac)) => {
            network.validate()?;
            firemage_errors::ensure_valid!(
                attachment.network == network.name && network.identity(attachment).is_ok(),
                "snapshot network does not match guest attachment"
            );
            let mut spec = manifest.spec.clone();
            spec.network
                .as_mut()
                .ok_or_else(|| firemage_errors::invalid!("snapshot network attachment is missing"))?
                .mac = Some(mac.clone());
            spec.validate()?;
            spec.ensure_resolved_mmds()?;
        }
        _ => {
            return Err(firemage_errors::invalid!(
                "snapshot network metadata is incomplete"
            ));
        }
    }
    Ok(())
}

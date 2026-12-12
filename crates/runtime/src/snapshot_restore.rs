use crate::Runtime;
use anyhow::Context;
use firemage_firecracker::Firecracker;
use firemage_wire::{VmSpec, WebTerminal};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::Path;
use tokio::io::AsyncReadExt;

impl Runtime {
    pub(crate) async fn ensure_restore_admission(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        spec.validate()?;
        self.validate_dependencies(&row.owner_id, spec).await?;
        self.ensure_isolation_policy(spec)?;
        self.validate_service_dependencies(&row.owner_id, spec)
            .await?;
        self.hardware()
            .ensure_hardware_spec(&row.id, &row.owner_id, spec)
            .await?;
        if let Some(network) = &spec.network {
            self.ensure_network_address_available(&row.owner_id, network, Some(&row.id))
                .await?;
        }
        Ok(())
    }
}

pub(crate) async fn reseed_metadata(fc: &Firecracker, spec: &VmSpec) -> anyhow::Result<()> {
    if let Some(metadata) = &spec.metadata {
        firemage_errors::ensure_valid!(
            spec.network
                .as_ref()
                .is_some_and(|net| net.address.is_some()),
            "Native MMDS requires IPv4; use a dual-stack network for metadata."
        );
        fc.call("PUT", "/mmds", metadata.clone()).await?;
    }
    Ok(())
}

pub(crate) fn saved_gateway_mac(
    record: &mut Value,
    spec: &VmSpec,
) -> anyhow::Result<Option<String>> {
    let value = record
        .as_object_mut()
        .context("invalid snapshot record")?
        .remove("gateway_mac");
    let Some(value) = value else {
        firemage_errors::ensure_state!(
            !spec
                .network
                .as_ref()
                .is_some_and(|net| net.address6.is_some()),
            "IPv6 snapshot lacks its saved gateway MAC; create a new snapshot"
        );
        return Ok(None);
    };
    let mac = value.as_str().context("invalid snapshot gateway MAC")?;
    anyhow::ensure!(
        spec.network.is_some(),
        "snapshot gateway MAC without a network"
    );
    firemage_wire::ensure_mac(mac).context("invalid snapshot gateway MAC")?;
    Ok(Some(mac.to_ascii_lowercase()))
}

/// Removes a record's `web_terminal`, which is compared by its limits only.
pub(crate) fn take_web_terminal(record: &mut Value) -> anyhow::Result<Option<WebTerminal>> {
    let value = record
        .as_object_mut()
        .context("invalid snapshot record")?
        .remove("web_terminal");
    serde_json::from_value(value.unwrap_or_default()).context("invalid snapshot web_terminal")
}

/// Startup preferences affect the next boot, so they do not change saved content identity.
pub(crate) fn normalize_mounts(record: &mut Value) -> anyhow::Result<()> {
    if let Some(value) = record.get_mut("mounts") {
        let mounts: Vec<firemage_wire::AttachmentDefinition> =
            serde_json::from_value(value.clone()).context("invalid snapshot mounts")?;
        *value = serde_json::to_value(
            mounts
                .iter()
                .map(|mount| mount.data_binding())
                .collect::<Vec<_>>(),
        )?;
    }
    Ok(())
}

pub(crate) async fn state_hash(path: &Path) -> anyhow::Result<String> {
    let mut file = tokio::fs::File::open(path).await?;
    let metadata = file.metadata().await?;
    anyhow::ensure!(
        metadata.is_file() && metadata.len() <= 64 * 1024 * 1024,
        "snapshot state must be a regular file up to 64 MiB"
    );
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    let mut total = 0;
    loop {
        let count = file.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        total += count;
        anyhow::ensure!(total <= 64 * 1024 * 1024, "snapshot state exceeds 64 MiB");
        hash.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

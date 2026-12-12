use crate::Runtime;
use anyhow::Context;
use firemage_errors::ExpectedContext;
use firemage_wire::VmSpec;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

impl Runtime {
    async fn snapshot_network(&self, owner: &str, spec: &VmSpec) -> anyhow::Result<Value> {
        let mut attachment = spec.network.clone();
        let definition = if let Some(attachment) = &mut attachment {
            let row = firemage_queries::network(&self.db, owner, &attachment.network).await?;
            attachment.network = row.id;
            serde_json::from_str::<Value>(&row.spec)?
        } else {
            Value::Null
        };
        Ok(json!({"attachment": attachment, "definition": definition}))
    }
    pub(crate) async fn record_snapshot(
        &self,
        row: &firemage_orm::vms::Model,
        state: &str,
        memory: &str,
    ) -> anyhow::Result<()> {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if !spec.memory_management.reclaim
            && spec.security.mode != firemage_wire::IsolationMode::Jailed
            && spec.network.is_none()
            && !self.is_restricted_network(&row.owner_id, &spec).await?
            && spec.mounts.is_empty()
            && self.guest_boot_snapshot(&row.id)?.is_none()
            && self.rootfs_generation(&row.id)?.is_none()
        {
            return Ok(());
        }
        let mut record = self.snapshot_record(row, state, memory).await?;
        if spec.network.is_some() {
            record["gateway_mac"] = firemage_network::current_tap_mac(&row.id).await?.into();
        }
        let path = self.snapshot_record_path(&row.id, &record)?;
        firemage_config::write_private(&path, &serde_json::to_vec(&record)?)?;
        tracing::debug!(vm = %row.id, path = %path.display(), "snapshot record written");
        Ok(())
    }
    pub(crate) async fn ensure_snapshot(
        &self,
        row: &firemage_orm::vms::Model,
        state: &str,
        memory: &str,
    ) -> anyhow::Result<Option<String>> {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if !spec.memory_management.reclaim
            && spec.security.mode != firemage_wire::IsolationMode::Jailed
            && spec.network.is_none()
            && !self.is_restricted_network(&row.owner_id, &spec).await?
            && spec.mounts.is_empty()
            && self.guest_boot_snapshot(&row.id)?.is_none()
            && self.rootfs_generation(&row.id)?.is_none()
            && !self.has_snapshot_record(&row.id, state).await?
        {
            return Ok(None);
        }
        let mut expected = self.snapshot_record(row, state, memory).await?;
        let path = self.snapshot_record_path(&row.id, &expected)?;
        let saved_bytes = match tokio::fs::read(path).await {
            Ok(bytes) => bytes,
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && !spec.memory_management.reclaim
                    && spec.security.mode != firemage_wire::IsolationMode::Jailed
                    && !self.is_restricted_network(&row.owner_id, &spec).await?
                    && !spec
                        .network
                        .as_ref()
                        .is_some_and(|net| net.address6.is_some())
                    && spec.mounts.is_empty()
                    && self.rootfs_generation(&row.id)?.is_none() =>
            {
                self.clear_guest_boot_snapshot(&row.id)?;
                return Ok(None);
            }
            Err(error) => {
                return Err(error).expected(
                    firemage_errors::Kind::Conflict,
                    "restore requires a snapshot created by this VM through Firemage",
                );
            }
        };
        let mut saved: Value = serde_json::from_slice(&saved_bytes)?;
        let gateway_mac = super::snapshot_restore::saved_gateway_mac(&mut saved, &spec)?;
        let saved_boot = saved
            .as_object_mut()
            .and_then(|record| record.remove("guest_boot"));
        self.ensure_mount_snapshot_control(&spec, saved_boot.as_ref())?;
        expected
            .as_object_mut()
            .context("invalid snapshot record")?
            .remove("guest_boot");
        self.normalize_snapshot_network(&row.owner_id, &mut saved, &mut expected)
            .await?;
        super::snapshot_restore::normalize_mounts(&mut saved)?;
        // The restored helper keeps the session limits and main PTY it booted with.
        firemage_wire::ensure_same_terminal_limits(
            super::snapshot_restore::take_web_terminal(&mut saved)?.as_ref(),
            super::snapshot_restore::take_web_terminal(&mut expected)?.as_ref(),
        )?;
        firemage_errors::ensure_state!(
            saved.get("workload_tty") == expected.get("workload_tty"),
            "workload.tty settings changed since this snapshot; restore them to restore it"
        );
        firemage_errors::ensure_state!(
            saved == expected,
            "snapshot provenance or network configuration changed; restore requires this VM's unchanged managed snapshot"
        );
        if let Some(boot) = saved_boot {
            self.restore_guest_boot_snapshot(&row.id, &boot)?;
        } else {
            self.clear_guest_boot_snapshot(&row.id)?;
        }
        tracing::debug!(vm = %row.id, "snapshot record matches this VM");
        Ok(gateway_mac)
    }
    async fn snapshot_record(
        &self,
        row: &firemage_orm::vms::Model,
        state: &str,
        memory: &str,
    ) -> anyhow::Result<Value> {
        let state = tokio::fs::canonicalize(state).await?;
        let memory = tokio::fs::canonicalize(memory).await?;
        anyhow::ensure!(
            tokio::fs::metadata(&memory).await?.is_file(),
            "snapshot memory must be a regular file"
        );
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let mut record = json!({"version": 2, "vm_id": row.id, "state": state, "memory": memory, "state_sha256": super::snapshot_restore::state_hash(&state).await?, "network": self.snapshot_network(&row.owner_id, &spec).await?, "security": spec.security});
        if spec.memory_management.reclaim {
            record["memory_management"] = serde_json::to_value(spec.memory_management)?;
        }
        if let Some(boot) = self.guest_boot_snapshot(&row.id)? {
            record["guest_boot"] = boot;
        }
        if let Some(generation) = self.rootfs_generation(&row.id)? {
            record["rootfs_generation"] = generation.into();
        }
        if let Some(terminal) = &spec.web_terminal {
            record["web_terminal"] = serde_json::to_value(terminal)?;
        }
        if !spec.mounts.is_empty() {
            let bindings: Vec<_> = spec
                .mounts
                .iter()
                .map(|mount| mount.data_binding())
                .collect();
            record["mounts"] = serde_json::to_value(bindings)?;
        }
        // Volumes stay attached in place, so a restore requires the same definitions.
        if !spec.volumes.is_empty() {
            record["volumes"] = serde_json::to_value(&spec.volumes)?;
        }
        // Only set when on, so records from before `workload.tty` still compare equal.
        if let Some(main) = firemage_wire::main_config(&spec) {
            record["workload_tty"] = serde_json::to_value(main)?;
        }
        Ok(record)
    }
    async fn has_snapshot_record(&self, id: &str, state: &str) -> anyhow::Result<bool> {
        let state = tokio::fs::canonicalize(state).await?;
        let path = self.snapshot_record_path(id, &json!({"state": state}))?;
        Ok(tokio::fs::try_exists(path).await?)
    }
    fn snapshot_record_path(&self, id: &str, record: &Value) -> anyhow::Result<PathBuf> {
        let state = record["state"]
            .as_str()
            .context("invalid snapshot state path")?;
        Ok(self
            .directory(id)
            .join("snapshots")
            .join(format!("{:x}.json", Sha256::digest(state.as_bytes()))))
    }
}
impl Runtime {
    async fn normalize_snapshot_network(
        &self,
        owner: &str,
        saved: &mut Value,
        expected: &mut Value,
    ) -> anyhow::Result<()> {
        if saved.get("version").is_none() {
            expected
                .as_object_mut()
                .context("invalid expected snapshot record")?
                .remove("version");
            if let Some(attachment) = saved
                .get("network")
                .and_then(|network| network.get("attachment"))
                && !attachment.is_null()
            {
                let name = attachment
                    .get("network")
                    .and_then(Value::as_str)
                    .context("invalid legacy snapshot network reference")?;
                anyhow::ensure!(
                    saved["network"]["definition"]["name"].as_str() == Some(name),
                    "legacy snapshot network name differs from its definition"
                );
                let network = firemage_queries::network_by_name(&self.db, owner, name).await
                    .expected(firemage_errors::Kind::Conflict, "legacy private snapshot network was renamed or removed; restore requires its original network name")?;
                firemage_errors::ensure_state!(
                    expected["network"]["attachment"]["network"] == network.id,
                    "legacy snapshot belongs to another network"
                );
                saved
                    .get_mut("network")
                    .and_then(|network| network.get_mut("attachment"))
                    .and_then(Value::as_object_mut)
                    .context("invalid legacy snapshot attachment")?
                    .insert("network".into(), Value::String(network.id));
            }
        }
        for record in [saved, expected] {
            if let Some(definition) = record
                .get_mut("network")
                .and_then(|network| network.get_mut("definition"))
                .and_then(Value::as_object_mut)
            {
                definition.remove("name");
            }
        }
        Ok(())
    }
}

// Loads a snapshot, naming a Firecracker release mismatch instead of the raw format fault.
pub(crate) async fn load_snapshot(
    fc: &firemage_firecracker::Firecracker,
    load: Value,
) -> anyhow::Result<()> {
    let started = std::time::Instant::now();
    fc.call("PUT", "/snapshot/load", load)
        .await
        .map_err(describe_load_error)?;
    // Callers run in the VM's span, which ties this to its log.
    let elapsed_ms = started.elapsed().as_millis() as u64;
    tracing::info!(elapsed_ms, "snapshot loaded");
    Ok(())
}

// Upstream `SnapshotError::InvalidFormatVersion` in `src/vmm/src/snapshot/mod.rs` renders as
// "Invalid data version: {0}"; recheck the text when upgrading Firecracker.
fn describe_load_error(error: anyhow::Error) -> anyhow::Error {
    if error.to_string().contains("Invalid data version") {
        firemage_errors::conflict!(
            "snapshot was saved by an incompatible Firecracker release and cannot be restored on this host ({error})"
        )
    } else {
        error
    }
}

#[cfg(test)]
mod tests;

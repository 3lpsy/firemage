use super::VmUpdateDeferred;
use crate::Runtime;
use firemage_wire::{VmChangedField, VmSpec, VmUpdateMode};

impl Runtime {
    /// Refuses what the VM's state cannot take as deferred; other errors stay failures.
    pub(super) async fn preflight_live_edit(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        changes: &[VmChangedField],
    ) -> anyhow::Result<()> {
        let status = self.update_status(&row.owner_id, &row.id).await?;
        for change in changes {
            let capability = status
                .fields
                .iter()
                .find(|field| field.field == change.field);
            let reason = match capability {
                Some(capability) if capability.mode == VmUpdateMode::Live => continue,
                Some(capability) => format!(
                    "{}: {}",
                    change.field,
                    capability.reason.as_deref().unwrap_or("Requires restart")
                ),
                None => format!("Requires restart: {}", change.field),
            };
            return Err(VmUpdateDeferred::error(changes, reason));
        }
        if changes.iter().any(|f| f.field == "mounts") {
            let previous: VmSpec = serde_json::from_str(&row.spec)?;
            let roots = |mounts: &[firemage_wire::AttachmentDefinition]| {
                mounts
                    .iter()
                    .filter(|mount| mount.is_guest_read_only())
                    .map(|mount| (mount.mount_id.clone(), mount.guest_path.clone()))
                    .collect::<std::collections::BTreeSet<_>>()
            };
            if roots(&previous.mounts) != roots(&spec.mounts) {
                return Err(VmUpdateDeferred::error(
                    changes,
                    "Stop the VM before adding, removing, or changing a read-only guest mount",
                ));
            }
            let status = self.guest_control_status(row, spec).await?;
            let bindings = self
                .live_mount_bindings(row, spec, &status, &Default::default())
                .await?;
            let request = firemage_guest_control_protocol::Request {
                version: firemage_guest_control_protocol::VERSION,
                request_id: uuid::Uuid::new_v4().to_string(),
                expected_generation: status.generation,
                generation: status
                    .generation
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("guest generation exhausted"))?,
                command: firemage_guest_control_protocol::Command::ReplaceMounts { bindings },
            };
            request.ensure_valid()?;
            firemage_guest_control_protocol::encode(&request)?;
            self.mounts_preflight(&row.owner_id, &row.id, spec).await?;
        }
        if changes.iter().any(|f| f.field == "services") {
            self.services_preflight(&row.owner_id, spec).await?;
        }
        if changes.iter().any(|f| f.field == "security.cpu_percent") {
            self.ensure_live_cpu(row, spec).await?;
        }
        if changes
            .iter()
            .any(|f| f.field.starts_with("egress") || f.field == "socks_listener")
        {
            let previous: VmSpec = serde_json::from_str(&row.spec)?;
            let before = self.configured_egress(&row.owner_id, &previous).await?;
            let after = self.effective_egress(&row.owner_id, spec).await?;
            if !(after.as_ref().is_none_or(|p| p.http.is_none())
                || before.as_ref().is_some_and(|p| p.http.is_some())
                || self.directory(&row.id).join("egress-bootstrap").exists())
            {
                return Err(VmUpdateDeferred::error(
                    changes,
                    "HTTP egress requires restart with proxy bootstrap",
                ));
            }
        }
        Ok(())
    }
}

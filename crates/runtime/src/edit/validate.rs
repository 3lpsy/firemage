use super::Defer;
use crate::Runtime;
use firemage_wire::VmSpec;
use tokio::sync::OwnedMutexGuard;

pub(super) struct EditGuards {
    /// The inline egress policy this edit imported, discarded if the edit is not saved.
    pub(super) imported_egress: Option<String>,
    _assets: OwnedMutexGuard<()>,
    _kernels: OwnedMutexGuard<()>,
    _networks: OwnedMutexGuard<()>,
}

impl Runtime {
    /// Retain catalog locks until an offline edit persists so validated dependencies and
    /// network addresses cannot change between validation and publication.
    pub(super) async fn normalize_vm_edit(
        &self,
        owner: &str,
        row: &firemage_orm::vms::Model,
        spec: &mut VmSpec,
    ) -> anyhow::Result<EditGuards> {
        let id = &row.id;
        let _asset_guard = self.lock("file-assets").await;
        let _kernel_guard = self.lock("kernels").await;
        self.normalize_kernel(spec)?;
        self.ensure_isolation_policy(spec)?;
        self.ensure_shell_socket_fits(spec)?;
        let network_guard = self.lock("networks").await;
        self.normalize_network(owner, spec).await?;
        let previous: VmSpec = serde_json::from_str(&row.spec)?;
        firemage_runtime_file_assets::normalize_attachment_ids(spec, Some(&previous))?;
        self.assign_network_identity(owner, spec, Some(&previous), Some(id))
            .await?;
        spec.normalize_kind();

        firemage_errors::ensure_valid!(
            previous.socket == spec.socket && previous.security.mode == spec.security.mode,
            "attached socket or isolation mode cannot be changed; define a new VM"
        );
        if !matches!(row.state.as_str(), "defined" | "stopped" | "failed") {
            ensure_live_fields(&firemage_wire::vm_changed_fields(&previous, spec)?)?;
        }
        self.validate_dependencies(owner, spec).await?;
        self.ensure_added_names_free(owner, id, spec).await?;
        self.assets()
            .ensure_userdata_asset_locked(owner, spec)
            .await?;
        self.hardware()
            .ensure_hardware_spec(id, owner, spec)
            .await?;
        if let Some(network) = &spec.network {
            self.ensure_network_address_available(owner, network, Some(id))
                .await?;
        }
        self.ensure_rootfs_edit(row, &previous, spec).await?;
        let drive_ids: std::collections::HashSet<_> = previous
            .drives
            .iter()
            .chain(&spec.drives)
            .map(|drive| &drive.id)
            .collect();
        for drive_id in drive_ids {
            if !spec.kind().is_job()
                && self
                    .directory(id)
                    .join(format!("drive-{drive_id}.img"))
                    .try_exists()?
            {
                let old = previous.drives.iter().find(|drive| &drive.id == drive_id);
                let new = spec.drives.iter().find(|drive| &drive.id == drive_id);
                firemage_errors::ensure_valid!(
                    old.is_some()
                        && new.is_some()
                        && serde_json::to_value(old)? == serde_json::to_value(new)?,
                    "existing VM drive {drive_id} cannot be replaced or removed; define a new VM to change it"
                );
            }
        }
        spec.ensure_drive_ids(Some(&previous))?;
        firemage_wire::ensure_alias_change("VM name", &spec.name, Some(&previous.name))?;
        self.ensure_volume_edit(id, &previous, spec)?;
        self.ensure_live_update_active(id).or_defer(&[])?;
        // Stamp a stopped Job before changing its inputs so its next start rebuilds the base.
        if spec.kind().is_job() && matches!(row.state.as_str(), "defined" | "stopped" | "failed") {
            self.ensure_base_stamp(id, &previous)?;
        }
        let imported_egress = self.normalize_egress(owner, spec, Some(&previous)).await?;
        if let Err(error) = spec.validate() {
            self.discard_imported_egress(owner, imported_egress).await;
            return Err(error);
        }
        Ok(EditGuards {
            imported_egress,
            _assets: _asset_guard,
            _kernels: _kernel_guard,
            _networks: network_guard,
        })
    }
}

pub(super) fn ensure_live_fields(fields: &[firemage_wire::VmChangedField]) -> anyhow::Result<()> {
    let restart: Vec<_> = fields
        .iter()
        .filter(|field| field.requires_restart)
        .map(|field| field.field.as_str())
        .collect();
    if restart.is_empty() {
        return Ok(());
    }
    Err(super::VmUpdateDeferred::error(
        fields,
        format!(
            "Requires restart: {}. Stop the VM before saving these fields.",
            restart.join(", ")
        ),
    ))
}

use crate::{ImportOptions, Runtime};
use firemage_wire::{VmConfigDocument, VmSpec};

/// What converging a VM to a document would do, decided without writing anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VmPlan {
    Unchanged,
    /// The change would apply now, offline or live.
    Updated(Vec<String>),
    /// The change would wait for the VM to stop, as `converge` reports with `VmUpdateDeferred`.
    Pending {
        fields: Vec<String>,
        reason: String,
    },
}

impl Runtime {
    /// Plans `converge_vm_document` for VM `existing`: the same resolution and normalization
    /// an edit applies, then the changed fields classified by the VM's current state.
    pub async fn plan_vm_document(
        &self,
        owner: &str,
        doc: VmConfigDocument,
        existing: &str,
        options: ImportOptions,
    ) -> anyhow::Result<VmPlan> {
        let (mut spec, _) = self
            .resolve_vm_document(owner, doc, Some(existing), options)
            .await?;
        let row = firemage_queries::vm(&self.db, owner, existing).await?;
        let previous: VmSpec = serde_json::from_str(&row.spec)?;
        self.normalize_kernel(&mut spec)?;
        self.normalize_network(owner, &mut spec).await?;
        firemage_runtime_file_assets::normalize_attachment_ids(&mut spec, Some(&previous))?;
        {
            let _networks = self.lock("networks").await;
            self.assign_network_identity(owner, &mut spec, Some(&previous), Some(existing))
                .await?;
        }
        spec.normalize_kind();
        let mut fields = firemage_wire::vm_changed_fields(&previous, &spec)?;
        if self.is_egress_recovery_pending(&row)
            && !fields
                .iter()
                .any(|f| f.field.starts_with("egress") || f.field == "socks_listener")
        {
            fields.push(firemage_wire::VmChangedField {
                field: "egress_policies".into(),
                requires_restart: false,
            });
        }
        let names = fields.iter().map(|field| field.field.clone()).collect();
        if fields.is_empty() {
            return Ok(VmPlan::Unchanged);
        }
        if self.is_vm_stopped(&row).await {
            return Ok(VmPlan::Updated(names));
        }
        if !matches!(row.state.as_str(), "running" | "paused" | "ready") {
            return Ok(VmPlan::Pending {
                fields: names,
                reason: "VM state must settle before editing configuration".into(),
            });
        }
        match super::validate::ensure_live_fields(&fields) {
            Ok(()) => Ok(VmPlan::Updated(names)),
            Err(error) => match error.downcast::<super::VmUpdateDeferred>() {
                Ok(deferred) => Ok(VmPlan::Pending {
                    fields: names,
                    reason: deferred.reason,
                }),
                Err(error) => Err(error),
            },
        }
    }
}

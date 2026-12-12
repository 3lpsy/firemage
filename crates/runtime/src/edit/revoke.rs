use crate::{Runtime, edit::Journal};
use anyhow::Context;
use firemage_wire::{NetworkSpec, VmSpec};
use std::sync::Arc;

impl Runtime {
    pub(crate) async fn revoke_egress_policy(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let Some(manager) = self.egress.get() else {
            return Ok(());
        };
        let attachment = spec.network.as_ref().context("missing egress network")?;
        let network: NetworkSpec = serde_json::from_str(
            &firemage_queries::network(&self.db, &row.owner_id, &attachment.network)
                .await?
                .spec,
        )?;
        manager
            .replace_many(vec![firemage_egress_proxy::Replacement {
                id: row.id.clone(),
                identity: network.identity(attachment)?,
                policy: None,
                secrets: Arc::new(firemage_outbound::NoSecrets),
                unix_grants: Vec::new(),
            }])
            .await
    }

    pub(crate) async fn revoke_live_resources(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
        journal: &Journal,
    ) -> anyhow::Result<()> {
        if spec.web_terminal.is_none()
            && journal
                .fields
                .iter()
                .any(|field| field.starts_with("web_terminal"))
        {
            self.revoke_shell_connections(&row.id);
        }
        if journal.fields.iter().any(|field| field == "services") {
            self.services_revoke_removed(&row.id, spec).await;
        }
        let mut result = Ok(());
        if journal
            .fields
            .iter()
            .any(|field| field.starts_with("egress") || field == "socks_listener")
        {
            if let Err(error) = self.revoke_egress_policy(row, spec).await {
                self.unregister_egress(&row.id).await;
                result = Err(error);
            }
            if let Err(error) = firemage_network::quiesce(&self.network_routing()?, &row.id).await {
                result = Err(error);
                if firemage_network::suspend(&self.network_routing()?, &row.id)
                    .await
                    .is_err()
                    && let Err(error) =
                        firemage_runtime_process::stop(journal.pid, journal.process_start.clone())
                            .await
                {
                    result = Err(error);
                }
            }
        }
        for attachment in &journal.previous_mounts {
            if !spec
                .mounts
                .iter()
                .any(|current| current.is_data_binding_equal(attachment))
            {
                tracing::debug!(vm = %row.id, mount = %attachment.mount_id, "detaching mount removed by live edit");
                if let Err(error) = self.detach_live_mount(&row.id, &attachment.mount_id).await {
                    result = Err(error);
                }
            }
        }
        if let Err(error) = &result {
            tracing::warn!(vm = %row.id, journal = %journal.id, error = %format_args!("{error:#}"), "live edit revocation incomplete");
        }
        result
    }
}

use crate::Runtime;
use firemage_wire::{EgressPolicyInput, VmSpec};

impl Runtime {
    /// Import each legacy definition separately so unrelated VMs do not become coupled.
    pub async fn migrate_egress_catalog(&self) -> anyhow::Result<()> {
        let _catalog = self.lock("egress-catalog").await;
        for row in firemage_queries::vms(&self.db, None).await? {
            let mut spec: VmSpec = serde_json::from_str(&row.spec)?;
            if !spec.egress_policies.is_empty() || spec.egress.is_none() {
                continue;
            }
            self.import_inline_egress(&row.owner_id, &row.id, None, &mut spec)
                .await?;
            firemage_queries::set_vm_egress_policy(
                &self.db,
                &row.owner_id,
                &row.id,
                spec.egress_policies.first().map(String::as_str),
                spec.egress_http_port,
            )
            .await?;
        }
        Ok(())
    }
    /// Imports inline egress as a `vm-<uuid>` policy; an edit keeps the policy `previous`
    /// imported when the definition is unchanged, so a reapply neither duplicates nor relinks it.
    pub(crate) async fn normalize_egress(
        &self,
        owner: &str,
        spec: &mut VmSpec,
        previous: Option<&VmSpec>,
    ) -> anyhow::Result<()> {
        self.ensure_explicit_vm_sources(spec)?;
        if spec.egress.is_some() {
            anyhow::ensure!(
                spec.egress_policies.is_empty(),
                "choose a policy reference or inline egress, not both"
            );
            let imported = previous.and_then(|previous| match &*previous.egress_policies {
                [id] => Some(id.as_str()),
                _ => None,
            });
            self.import_inline_egress(owner, &uuid::Uuid::new_v4().to_string(), imported, spec)
                .await?;
        }
        Ok(())
    }
    async fn import_inline_egress(
        &self,
        owner: &str,
        key: &str,
        imported: Option<&str>,
        spec: &mut VmSpec,
    ) -> anyhow::Result<()> {
        let Some(policy) = spec.egress.clone() else {
            return Ok(());
        };
        policy.validate()?;
        self.ensure_explicit_policy_routes(&policy)?;
        self.resolve_unix_grants(owner, Some(&policy))?;
        let alias = format!("vm-{key}");
        spec.egress_http_port = spec.guest_proxy_port();
        let policies = firemage_queries::egress_policies(&self.db, Some(owner)).await?;
        let stored = |row: &firemage_orm::egress_policies::Model| {
            serde_json::from_str::<firemage_wire::EgressPolicy>(&row.spec)
        };
        let kept = policies.iter().find(|row| {
            Some(row.id.as_str()) == imported
                && row.alias.starts_with("vm-")
                && stored(row).is_ok_and(|stored| stored == policy)
        });
        let id = if let Some(kept) = kept {
            kept.id.clone()
        } else if let Some(existing) = policies.iter().find(|row| row.alias == alias) {
            anyhow::ensure!(
                stored(existing)? == policy,
                "legacy policy migration alias conflict"
            );
            existing.id.clone()
        } else {
            firemage_queries::insert_egress_policy(
                &self.db,
                owner,
                &EgressPolicyInput { alias, policy },
            )
            .await?
            .id
        };
        spec.egress = None;
        spec.egress_policies = vec![id].into();
        Ok(())
    }
}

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
    /// Returns the policy it inserted, which the caller discards if its write then fails.
    pub(crate) async fn normalize_egress(
        &self,
        owner: &str,
        spec: &mut VmSpec,
        previous: Option<&VmSpec>,
    ) -> anyhow::Result<Option<String>> {
        self.ensure_explicit_vm_sources(spec)?;
        if spec.egress.is_none() {
            return Ok(None);
        }
        firemage_errors::ensure_valid!(
            spec.egress_policies.is_empty(),
            "choose a policy reference or inline egress, not both"
        );
        let imported = previous.and_then(|previous| match &*previous.egress_policies {
            [id] => Some(id.as_str()),
            _ => None,
        });
        self.import_inline_egress(owner, &uuid::Uuid::new_v4().to_string(), imported, spec)
            .await
    }
    /// Removes a policy `normalize_egress` inserted for a create or edit that then failed. The
    /// delete refuses a policy a VM references, so a committed edit keeps its policy.
    pub(crate) async fn discard_imported_egress(&self, owner: &str, inserted: Option<String>) {
        let Some(id) = inserted else {
            return;
        };
        match firemage_queries::delete_egress_policy(&self.db, owner, &id).await {
            Err(error) if !error.is::<firemage_queries::CatalogInUse>() => {
                tracing::warn!(policy = %id, "removing an unused inline egress policy failed: {error:#}");
            }
            _ => {}
        }
    }
    async fn import_inline_egress(
        &self,
        owner: &str,
        key: &str,
        imported: Option<&str>,
        spec: &mut VmSpec,
    ) -> anyhow::Result<Option<String>> {
        let Some(policy) = spec.egress.clone() else {
            return Ok(None);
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
        let (id, inserted) = if let Some(kept) = kept {
            (kept.id.clone(), None)
        } else if let Some(existing) = policies.iter().find(|row| row.alias == alias) {
            firemage_errors::ensure_state!(
                stored(existing)? == policy,
                "legacy policy migration alias conflict"
            );
            (existing.id.clone(), None)
        } else {
            let id = firemage_queries::insert_egress_policy(
                &self.db,
                owner,
                &EgressPolicyInput { alias, policy },
            )
            .await?
            .id;
            (id.clone(), Some(id))
        };
        spec.egress = None;
        spec.egress_policies = vec![id].into();
        Ok(inserted)
    }
}

use crate::Runtime;
use firemage_wire::{
    EgressPolicyInput, EgressPolicyUpdate, UpstreamProxyInput, UpstreamProxyUpdate, VmSpec,
};

impl Runtime {
    pub async fn create_egress_policy(
        &self,
        owner: &str,
        input: EgressPolicyInput,
    ) -> anyhow::Result<firemage_orm::egress_policies::Model> {
        self.create_egress_policy_pinned(owner, input, &firemage_wire::CredentialPins::default())
            .await
    }
    pub async fn create_egress_policy_pinned(
        &self,
        owner: &str,
        input: EgressPolicyInput,
        pins: &firemage_wire::CredentialPins,
    ) -> anyhow::Result<firemage_orm::egress_policies::Model> {
        firemage_wire::ensure_alias("egress policy alias", &input.alias)?;
        let _credentials = self.lock("managed-identities").await;
        let _guard = self.lock("egress-catalog").await;
        self.credentials()
            .ensure_credential_pins(owner, pins)
            .await?;
        self.validate_policy_input(owner, &input).await?;
        firemage_queries::insert_egress_policy(&self.db, owner, &input).await
    }
    pub async fn create_upstream_proxy(
        &self,
        owner: &str,
        input: UpstreamProxyInput,
    ) -> anyhow::Result<firemage_orm::upstream_proxies::Model> {
        firemage_wire::ensure_alias("upstream proxy alias", &input.alias)?;
        let _credentials = self.lock("managed-identities").await;
        let _guard = self.lock("egress-catalog").await;
        self.validate_proxy_input(owner, &input).await?;
        firemage_queries::insert_upstream_proxy(&self.db, owner, &input).await
    }
    pub async fn delete_egress_policy(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        let _credentials = self.lock("managed-identities").await;
        let _guard = self.lock("egress-catalog").await;
        firemage_queries::delete_egress_policy(&self.db, owner, id).await
    }
    pub async fn delete_upstream_proxy(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        self.config.ensure_outbound_proxy_unreferenced(owner, id)?;
        let _credentials = self.lock("managed-identities").await;
        let _guard = self.lock("egress-catalog").await;
        firemage_queries::delete_upstream_proxy(&self.db, owner, id).await
    }
    pub async fn update_egress_policy(
        &self,
        owner: &str,
        id: &str,
        input: EgressPolicyUpdate,
    ) -> anyhow::Result<firemage_orm::egress_policies::Model> {
        self.update_egress_policy_pinned(
            owner,
            id,
            input,
            &firemage_wire::CredentialPins::default(),
        )
        .await
    }
    pub async fn update_egress_policy_pinned(
        &self,
        owner: &str,
        id: &str,
        input: EgressPolicyUpdate,
        pins: &firemage_wire::CredentialPins,
    ) -> anyhow::Result<firemage_orm::egress_policies::Model> {
        let _credentials = self.lock("managed-identities").await;
        let _guard = self.lock("egress-catalog").await;
        self.credentials()
            .ensure_credential_pins(owner, pins)
            .await?;
        let previous = firemage_queries::egress_policy(&self.db, owner, id).await?;
        if u64::try_from(previous.revision)? != input.revision {
            return Err(firemage_queries::CatalogRevisionConflict.into());
        }
        let alias = &input.input.alias;
        firemage_wire::ensure_alias_change("egress policy alias", alias, Some(&previous.alias))?;
        self.validate_policy_input(owner, &input.input).await?;
        let mut proposed = previous.clone();
        proposed.spec = serde_json::to_string(&input.input.policy)?;
        proposed.revision = previous
            .revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("policy revision overflow"))?;
        let rows = firemage_queries::policy_vms(&self.db, owner, id).await?;
        // Every saved revision is part of the applied generation, including a rename.
        let _vms = self.lock_egress_vms(&rows).await;
        let mut changes = Vec::new();
        for row in rows {
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            let policy = self
                .compose_egress(owner, &spec, Some(&proposed), None, true)
                .await?;
            if let Some(change) = self.live_change(row, policy).await? {
                changes.push(change);
            }
        }
        self.apply_egress_changes(
            changes,
            firemage_queries::update_egress_policy(&self.db, owner, id, &input),
        )
        .await
    }
    pub async fn update_upstream_proxy(
        &self,
        owner: &str,
        id: &str,
        input: UpstreamProxyUpdate,
    ) -> anyhow::Result<firemage_orm::upstream_proxies::Model> {
        let _credentials = self.lock("managed-identities").await;
        let _guard = self.lock("egress-catalog").await;
        let previous = firemage_queries::upstream_proxy(&self.db, owner, id).await?;
        if u64::try_from(previous.revision)? != input.revision {
            return Err(firemage_queries::CatalogRevisionConflict.into());
        }
        let alias = &input.input.alias;
        firemage_wire::ensure_alias_change("upstream proxy alias", alias, Some(&previous.alias))?;
        self.validate_proxy_input(owner, &input.input).await?;
        let mut proposed = previous.clone();
        proposed.alias.clone_from(alias);
        proposed.spec = serde_json::to_string(&input.input.proxy)?;
        proposed.ca_secret.clone_from(&input.input.ca_secret);
        let rows = firemage_queries::proxy_vms(&self.db, owner, id).await?;
        // An alias names host DNS grants, so a rename recomputes its VMs' egress too.
        if previous.spec == proposed.spec
            && previous.ca_secret == proposed.ca_secret
            && previous.alias == proposed.alias
            && rows.iter().all(|row| !self.is_egress_recovery_pending(row))
        {
            return firemage_queries::update_upstream_proxy(&self.db, owner, id, &input).await;
        }
        if rows.is_empty() {
            return firemage_queries::update_upstream_proxy(&self.db, owner, id, &input).await;
        }
        let proxy = self.resolve_catalog_proxy(owner, &proposed).await?;
        let _vms = self.lock_egress_vms(&rows).await;
        let mut changes = Vec::new();
        for row in rows {
            let spec: VmSpec = serde_json::from_str(&row.spec)?;
            let policy = self
                .compose_egress(owner, &spec, None, Some((id, &proxy)), true)
                .await?;
            if let Some(change) = self.live_change(row, policy).await? {
                changes.push(change);
            }
        }
        self.apply_egress_changes(
            changes,
            firemage_queries::update_upstream_proxy(&self.db, owner, id, &input),
        )
        .await
    }
    pub async fn assign_egress_policy(
        &self,
        owner: &str,
        id: &str,
        policy_id: Option<String>,
    ) -> anyhow::Result<firemage_wire::Vm> {
        self.assign_egress_policy_input(
            owner,
            id,
            serde_json::from_value(serde_json::to_value(policy_id)?)?,
        )
        .await
    }
    pub async fn assign_egress_policies(
        &self,
        owner: &str,
        id: &str,
        policy_ids: Vec<String>,
    ) -> anyhow::Result<firemage_wire::Vm> {
        self.assign_egress_policy_input(owner, id, policy_ids.into())
            .await
    }
    pub async fn assign_egress_policy_input(
        &self,
        owner: &str,
        id: &str,
        policy_ids: firemage_wire::PolicyAttachments,
    ) -> anyhow::Result<firemage_wire::Vm> {
        policy_ids.ensure_valid(firemage_wire::ensure_asset_id)?;
        let _credentials = self.lock("managed-identities").await;
        let _catalog = self.lock("egress-catalog").await;
        let _vm = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let mut spec: VmSpec = serde_json::from_str(&row.spec)?;
        firemage_errors::ensure_valid!(
            spec.egress_policies.len() <= 1 || policy_ids.is_explicit_list(),
            "this VM has multiple egress policies; send policy_ids explicitly"
        );
        if spec.egress_policies == policy_ids
            && spec.egress.is_none()
            && !self.is_egress_recovery_pending(&row)
        {
            return crate::view(row);
        }
        spec.egress_policies = policy_ids;
        spec.egress = None;
        self.update_locked(owner, id, spec).await
    }
}

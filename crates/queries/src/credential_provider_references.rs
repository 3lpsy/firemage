use sea_orm::{ConnectionTrait, prelude::*};

pub async fn is_credential_provider_egress_used(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
) -> anyhow::Result<bool> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(id)?;
    for row in crate::egress_policies(db, Some(owner)).await? {
        let policy: firemage_wire::EgressPolicy = serde_json::from_str(&row.spec)?;
        if policy.provider_references().contains(&id) {
            return Ok(true);
        }
    }
    for row in firemage_orm::vms::Entity::find()
        .filter(firemage_orm::vms::Column::OwnerId.eq(owner))
        .all(db)
        .await?
    {
        let spec: firemage_wire::VmSpec = serde_json::from_str(&row.spec)?;
        if spec
            .egress
            .as_ref()
            .is_some_and(|policy| policy.provider_references().contains(&id))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

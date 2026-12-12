use super::validation;
use firemage_orm::{egress_policies, egress_policy_proxies, vm_egress_policies, vms};
use sea_orm::{ConnectionTrait, QueryOrder, Set, TransactionTrait, prelude::*};

pub async fn policy_vms(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
) -> anyhow::Result<Vec<vms::Model>> {
    super::egress_policy(db, owner, id).await?;
    let bindings = vm_egress_policies::Entity::find()
        .filter(vm_egress_policies::Column::OwnerId.eq(owner))
        .filter(vm_egress_policies::Column::PolicyId.eq(id))
        .all(db)
        .await?;
    Ok(vms::Entity::find()
        .filter(vms::Column::OwnerId.eq(owner))
        .filter(vms::Column::Id.is_in(bindings.into_iter().map(|b| b.vm_id)))
        .order_by_asc(vms::Column::Name)
        .order_by_asc(vms::Column::Id)
        .all(db)
        .await?)
}
pub async fn proxy_policies(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
) -> anyhow::Result<Vec<egress_policies::Model>> {
    super::upstream_proxy(db, owner, id).await?;
    let bindings = egress_policy_proxies::Entity::find()
        .filter(egress_policy_proxies::Column::OwnerId.eq(owner))
        .filter(egress_policy_proxies::Column::ProxyId.eq(id))
        .all(db)
        .await?;
    Ok(egress_policies::Entity::find()
        .filter(egress_policies::Column::OwnerId.eq(owner))
        .filter(egress_policies::Column::Id.is_in(bindings.into_iter().map(|row| row.policy_id)))
        .order_by_asc(egress_policies::Column::Alias)
        .all(db)
        .await?)
}
pub async fn proxy_server_trusts(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
) -> anyhow::Result<Vec<firemage_wire::ServerTrust>> {
    super::upstream_proxy(db, owner, id).await?;
    let mut references = Vec::new();
    for row in crate::server_trusts(db, owner).await? {
        let trust: firemage_wire::ServerTrust = serde_json::from_str(&row.spec)?;
        if trust.configuration.proxy_id() == Some(id) {
            references.push(trust);
        }
    }
    Ok(references)
}

pub async fn proxy_vms(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
) -> anyhow::Result<Vec<vms::Model>> {
    let policies = proxy_policies(db, owner, id).await?;
    let bindings = vm_egress_policies::Entity::find()
        .filter(vm_egress_policies::Column::OwnerId.eq(owner))
        .filter(vm_egress_policies::Column::PolicyId.is_in(policies.into_iter().map(|p| p.id)))
        .all(db)
        .await?;
    Ok(vms::Entity::find()
        .filter(vms::Column::OwnerId.eq(owner))
        .filter(vms::Column::Id.is_in(bindings.into_iter().map(|b| b.vm_id)))
        .order_by_asc(vms::Column::Name)
        .order_by_asc(vms::Column::Id)
        .all(db)
        .await?)
}

/// Keep the restrictive catalog reference in the same transaction as the VM spec.
pub(crate) async fn bind_vm_egress(
    db: &impl ConnectionTrait,
    row: &vms::Model,
) -> anyhow::Result<()> {
    validation::ids(&row.owner_id, &row.id)?;
    super::ensure_vm_resource_proxies(db, row).await?;
    let spec: serde_json::Value = serde_json::from_str(&row.spec)?;
    firemage_errors::ensure_valid!(
        !(spec.get("egress_policy").is_some() && spec.get("egress_policies").is_some()),
        "choose egress_policies or legacy egress_policy, not both"
    );
    let policies: firemage_wire::PolicyAttachments = serde_json::from_value(
        spec.get("egress_policies")
            .or_else(|| spec.get("egress_policy"))
            .cloned()
            .unwrap_or(serde_json::Value::Null),
    )?;
    policies.ensure_valid(firemage_wire::ensure_asset_id)?;
    firemage_errors::ensure_valid!(
        policies.is_empty() || spec.get("egress").is_none_or(serde_json::Value::is_null),
        "choose catalog policies or inline egress, not both"
    );
    for id in policies.iter() {
        super::egress_policy(db, &row.owner_id, id).await?;
    }
    vm_egress_policies::Entity::delete_many()
        .filter(vm_egress_policies::Column::VmId.eq(&row.id))
        .exec(db)
        .await?;
    for (position, policy) in policies.iter().enumerate() {
        vm_egress_policies::ActiveModel {
            vm_id: Set(row.id.clone()),
            owner_id: Set(row.owner_id.clone()),
            policy_id: Set(policy.clone()),
            position: Set(i32::try_from(position)?),
        }
        .insert(db)
        .await?;
    }
    Ok(())
}

pub async fn set_vm_egress_policy(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
    policy_id: Option<&str>,
    http_port: u16,
) -> anyhow::Result<vms::Model> {
    validation::ids(owner, id)?;
    if let Some(policy) = policy_id {
        firemage_wire::ensure_asset_id(policy)?;
    }
    firemage_errors::ensure_valid!(http_port >= 1024, "egress HTTP port must be at least 1024");
    let tx = db.begin().await?;
    let row = vms::Entity::find_by_id(id)
        .filter(vms::Column::OwnerId.eq(owner))
        .one(&tx)
        .await?
        .ok_or(crate::NotFound("VM"))?;
    let mut spec: serde_json::Value = serde_json::from_str(&row.spec)?;
    anyhow::ensure!(spec.is_object(), "invalid VM specification");
    firemage_errors::ensure_valid!(
        spec["egress_policies"]
            .as_array()
            .is_none_or(|ids| ids.len() <= 1),
        "legacy assignment cannot replace multiple egress policies"
    );
    spec.as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("stored VM specification must be an object"))?
        .remove("egress_policy");
    spec["egress_policies"] = serde_json::to_value(policy_id.into_iter().collect::<Vec<_>>())?;
    spec["egress_http_port"] = http_port.into();
    spec["egress"] = serde_json::Value::Null;
    let mut active: vms::ActiveModel = row.into();
    active.spec = Set(serde_json::to_string(&spec)?);
    let row = active.update(&tx).await?;
    bind_vm_egress(&tx, &row).await?;
    tx.commit().await?;
    Ok(row)
}

/// Replace the deduplicated references inside the same transaction as policy JSON.
pub(crate) async fn replace_policy_proxies(
    db: &impl ConnectionTrait,
    row: &egress_policies::Model,
) -> anyhow::Result<()> {
    let policy: firemage_wire::EgressPolicy = serde_json::from_str(&row.spec)?;
    egress_policy_proxies::Entity::delete_many()
        .filter(egress_policy_proxies::Column::PolicyId.eq(&row.id))
        .filter(egress_policy_proxies::Column::OwnerId.eq(&row.owner_id))
        .exec(db)
        .await?;
    for id in policy.proxy_references() {
        super::upstream_proxy(db, &row.owner_id, id).await?;
        egress_policy_proxies::ActiveModel {
            policy_id: Set(row.id.clone()),
            owner_id: Set(row.owner_id.clone()),
            proxy_id: Set(id.into()),
        }
        .insert(db)
        .await?;
    }
    Ok(())
}

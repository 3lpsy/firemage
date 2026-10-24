use firemage_orm::{credential_providers, egress_policies, upstream_proxies, vms};
use firemage_wire::{Asset, EnvironmentValue, VmSpec};
use sea_orm::{ConnectionTrait, QueryOrder, prelude::*};

/// Labels the owner's catalog and VM references before secret deletion or credential import.
pub async fn secret_referrers(
    db: &impl ConnectionTrait,
    owner: &str,
    secret: &str,
) -> anyhow::Result<Vec<String>> {
    let mut found = Vec::new();
    for row in crate::owner_catalog_sources(db, owner).await? {
        let source: firemage_wire::RemoteResourceSource = serde_json::from_str(&row.source)?;
        if source.auth.secret_names().iter().any(|name| name == secret) {
            found.push(format!("{} source {}", row.resource_kind, row.resource_id));
        }
    }
    for row in crate::service_maps(db, owner).await? {
        let map: firemage_wire::ServiceMapDefinition = serde_json::from_str(&row.spec)?;
        if map.secret_names().contains(&secret) {
            found.push(format!("service map {}", row.alias));
        }
    }
    for row in credential_providers::Entity::find()
        .filter(credential_providers::Column::OwnerId.eq(owner))
        .order_by_asc(credential_providers::Column::Name)
        .all(db)
        .await?
    {
        let source: firemage_wire::ProviderSource = serde_json::from_str(&row.spec)?;
        if source.secret_names().contains(&secret) {
            found.push(format!("credential provider {}", row.name));
        }
    }
    for row in egress_policies::Entity::find()
        .filter(egress_policies::Column::OwnerId.eq(owner))
        .order_by_asc(egress_policies::Column::Alias)
        .all(db)
        .await?
    {
        let policy: firemage_wire::EgressPolicy = serde_json::from_str(&row.spec)?;
        if policy.secret_names().contains(&secret) {
            found.push(format!("egress policy {}", row.alias));
        }
    }
    for row in upstream_proxies::Entity::find()
        .filter(upstream_proxies::Column::OwnerId.eq(owner))
        .order_by_asc(upstream_proxies::Column::Alias)
        .all(db)
        .await?
    {
        let proxy: firemage_wire::UpstreamProxy = serde_json::from_str(&row.spec)?;
        let mut names = [&proxy.username, &proxy.password]
            .into_iter()
            .flatten()
            .filter_map(|source| source.secret_name());
        if row.ca_secret.as_deref() == Some(secret) || names.any(|name| name == secret) {
            found.push(format!("upstream proxy {}", row.alias));
        }
    }
    for row in vms::Entity::find()
        .filter(vms::Column::OwnerId.eq(owner))
        .order_by_asc(vms::Column::Name)
        .order_by_asc(vms::Column::Id)
        .all(db)
        .await?
    {
        let spec: VmSpec = serde_json::from_str(&row.spec).map_err(|_| {
            anyhow::anyhow!(
                "cannot inspect secret references for VM {}; repair its stored configuration before deleting or importing this secret",
                row.id
            )
        })?;
        if is_vm_secret_reference(&spec, secret) {
            found.push(format!("VM {}", row.name));
        }
    }
    Ok(found)
}

fn is_vm_secret_reference(spec: &VmSpec, secret: &str) -> bool {
    spec.environment
        .values()
        .any(|value| matches!(value, EnvironmentValue::Secret { secret: name } if name == secret))
        || spec
            .secret_attachments
            .iter()
            .any(|value| value.secret == secret)
        || spec
            .egress
            .as_ref()
            .is_some_and(|policy| policy.secret_names().contains(&secret))
        || spec
            .kernel
            .iter()
            .chain(&spec.rootfs)
            .chain(&spec.initrd)
            .chain(spec.drives.iter().map(|drive| &drive.asset))
            .any(|asset| {
                matches!(asset, Asset::Oci { registry: Some(access), .. }
                if access.secret_names().contains(&secret))
            })
}

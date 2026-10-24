use firemage_orm::vms;
use firemage_wire::{OutboundRoute, VmSpec};
use sea_orm::{ConnectionTrait, QueryOrder, prelude::*};

/// Current VM source routes are renewable authority; historical run/snapshot records are not.
pub async fn proxy_resource_vms(
    db: &impl ConnectionTrait,
    owner: &str,
    proxy: &str,
) -> anyhow::Result<Vec<vms::Model>> {
    super::upstream_proxy(db, owner, proxy).await?;
    let rows = vms::Entity::find()
        .filter(vms::Column::OwnerId.eq(owner))
        .order_by_asc(vms::Column::Name)
        .all(db)
        .await?;
    let mut references = Vec::new();
    for row in rows {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if spec.resource_connections().any(|connection| {
            matches!(&connection.route,
            OutboundRoute::Proxy { proxy: id } if id == proxy)
        }) {
            references.push(row);
        }
    }
    Ok(references)
}

/// Call within the same transaction that writes a VM, so proxy deletion cannot race admission.
pub(crate) async fn ensure_vm_resource_proxies(
    db: &impl ConnectionTrait,
    row: &vms::Model,
) -> anyhow::Result<()> {
    let spec: VmSpec = serde_json::from_str(&row.spec)?;
    for connection in spec.resource_connections() {
        connection.validate()?;
        if let OutboundRoute::Proxy { proxy } = &connection.route {
            super::upstream_proxy(db, &row.owner_id, proxy).await?;
        }
    }
    Ok(())
}

pub async fn proxy_resource_mounts(
    db: &impl ConnectionTrait,
    owner: &str,
    proxy: &str,
) -> anyhow::Result<Vec<firemage_orm::mounts::Model>> {
    super::upstream_proxy(db, owner, proxy).await?;
    let mut references = Vec::new();
    for row in crate::mounts_owned(db, owner).await? {
        let definition: firemage_wire::MountDefinition = serde_json::from_str(&row.spec)?;
        if let firemage_wire::MountSource::S3 {
            connection,
            upstream_proxy,
            ..
        } = definition.source
        {
            let id = match connection.as_ref().map(|connection| &connection.route) {
                Some(OutboundRoute::Proxy { proxy }) => Some(proxy.as_str()),
                Some(OutboundRoute::Direct) => None,
                None => upstream_proxy.as_deref(),
            };
            if id == Some(proxy) {
                references.push(row);
            }
        }
    }
    Ok(references)
}

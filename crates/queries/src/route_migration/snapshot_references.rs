use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter};

/// Migrated archive policies retain proxy references while the same owned archive exists.
pub(crate) async fn is_migrated_snapshot_proxy_referenced(
    db: &impl ConnectionTrait,
    owner: &str,
    proxy: &str,
) -> anyhow::Result<bool> {
    let Some(marker) = super::outbound_migration(db).await? else {
        return Ok(false);
    };
    let views: Vec<super::RouteMigrationSnapshot> = serde_json::from_str(&marker.snapshot_routes)?;
    for view in views {
        if view.owner != owner || !view.policy.proxy_references().contains(proxy) {
            continue;
        }
        if let Some(snapshot) = firemage_orm::snapshots::Entity::find_by_id(&view.id)
            .filter(firemage_orm::snapshots::Column::OwnerId.eq(owner))
            .one(db)
            .await?
            && snapshot.sha256 == view.sha256
        {
            return Ok(true);
        }
    }
    Ok(false)
}

use sea_orm::{DatabaseConnection, EntityTrait, QuerySelect};

pub async fn migration_mounts(
    db: &DatabaseConnection,
) -> anyhow::Result<Vec<firemage_orm::mounts::Model>> {
    let rows = firemage_orm::mounts::Entity::find()
        .limit(100_001)
        .all(db)
        .await?;
    anyhow::ensure!(
        rows.len() <= 100_000,
        "too many mounts for outbound migration"
    );
    Ok(rows)
}
pub async fn migration_trusts(
    db: &DatabaseConnection,
) -> anyhow::Result<Vec<firemage_orm::managed_server_trust::Model>> {
    let rows = firemage_orm::managed_server_trust::Entity::find()
        .limit(100_001)
        .all(db)
        .await?;
    anyhow::ensure!(
        rows.len() <= 100_000,
        "too many trusts for outbound migration"
    );
    Ok(rows)
}

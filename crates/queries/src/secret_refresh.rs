use firemage_orm::secret_refresh_generations;
use sea_orm::{
    ActiveModelTrait, ConnectionTrait, DatabaseConnection, EntityTrait, Set, TransactionTrait,
};

/// Owners without an explicit refresh retain generation zero across upgrades and restarts.
pub async fn secret_refresh_generation(
    db: &impl ConnectionTrait,
    owner: &str,
) -> anyhow::Result<u64> {
    firemage_wire::ensure_asset_id(owner)?;
    let row = secret_refresh_generations::Entity::find_by_id(owner)
        .one(db)
        .await?;
    Ok(u64::try_from(row.map_or(0, |row| row.generation))?)
}

/// Serialize refresh with graph edits and catalog publication, including other process writers.
pub async fn refresh_secret_generation(
    db: &DatabaseConnection,
    owner: &str,
    name: &str,
    is_local: bool,
) -> anyhow::Result<u64> {
    firemage_wire::ensure_name(name)?;
    let tx = db.begin().await?;
    crate::reserve_secret_graph(&tx, owner).await?;
    let user = crate::user(&tx, owner).await?;
    firemage_errors::ensure_state!(
        !user.disabled || is_local && owner == crate::DIRECT_OWNER_ID,
        "secret owner is disabled"
    );
    crate::secret(&tx, owner, name).await?;
    let previous = secret_refresh_generations::Entity::find_by_id(owner)
        .one(&tx)
        .await?;
    let generation = previous
        .as_ref()
        .map_or(0, |row| row.generation)
        .checked_add(1)
        .ok_or_else(|| anyhow::anyhow!("secret refresh generation exhausted"))?;
    let row = secret_refresh_generations::ActiveModel {
        owner_id: Set(owner.into()),
        generation: Set(generation),
    };
    if previous.is_some() {
        row.update(&tx).await?;
    } else {
        row.insert(&tx).await?;
    }
    tx.commit().await?;
    Ok(u64::try_from(generation)?)
}

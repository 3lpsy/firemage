use firemage_orm::asset_host_keys;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, Set, TransactionTrait,
};

pub async fn asset_host_keys(
    db: &impl ConnectionTrait,
    owner: &str,
    asset: &str,
) -> anyhow::Result<Vec<asset_host_keys::Model>> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(asset)?;
    Ok(asset_host_keys::Entity::find()
        .filter(asset_host_keys::Column::OwnerId.eq(owner))
        .filter(asset_host_keys::Column::AssetId.eq(asset))
        .all(db)
        .await?)
}
/// Writer serialization makes first-use enrollment compare-and-set across independent runtimes.
pub async fn ensure_asset_host_key(
    db: &sea_orm::DatabaseConnection,
    owner: &str,
    asset: &str,
    host: &str,
    port: u16,
    key: &str,
) -> anyhow::Result<()> {
    validate_endpoint(host, port, key)?;
    let host = host.to_ascii_lowercase();
    let host = host.as_str();
    let tx = db.begin().await?;
    crate::reserve_secret_graph(&tx, owner).await?;
    crate::file_asset(&tx, owner, asset).await?;
    let current = asset_host_keys(&tx, owner, asset).await?;
    if let Some(old) = current
        .iter()
        .find(|old| old.host == host && old.port == i32::from(port))
    {
        if !(old.public_key == key) {
            return Err(firemage_errors::upstream!("Git SSH host key changed"));
        };
    } else {
        firemage_errors::ensure_valid!(current.len() < 64, "too many Git SSH host keys");
        asset_host_keys::ActiveModel {
            owner_id: Set(owner.into()),
            asset_id: Set(asset.into()),
            host: Set(host.into()),
            port: Set(i32::from(port)),
            public_key: Set(key.into()),
        }
        .insert(&tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
pub async fn replace_asset_host_keys(
    db: &impl ConnectionTrait,
    owner: &str,
    asset: &str,
    keys: &[asset_host_keys::Model],
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(asset)?;
    firemage_errors::ensure_valid!(keys.len() <= 64, "too many Git SSH host keys");
    for row in keys {
        firemage_errors::ensure_valid!(
            row.owner_id == owner && row.asset_id == asset,
            "invalid Git SSH host key owner"
        );
        validate_endpoint(&row.host, u16::try_from(row.port)?, &row.public_key)?;
    }
    asset_host_keys::Entity::delete_many()
        .filter(asset_host_keys::Column::OwnerId.eq(owner))
        .filter(asset_host_keys::Column::AssetId.eq(asset))
        .exec(db)
        .await?;
    for row in keys {
        firemage_errors::ensure_valid!(
            row.owner_id == owner
                && row.asset_id == asset
                && !row.host.is_empty()
                && row.host.len() <= 253
                && (1..=65535).contains(&row.port)
                && row.public_key.len() <= 16384,
            "invalid Git SSH host key record"
        );
        let active: asset_host_keys::ActiveModel = row.clone().into();
        active.insert(db).await?;
    }
    Ok(())
}

fn validate_endpoint(host: &str, port: u16, key: &str) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        !host.is_empty()
            && host.len() <= 253
            && !host.chars().any(|c| c.is_control() || c.is_whitespace())
            && port != 0
            && !key.is_empty()
            && key.len() <= 16384
            && !key.contains(['\r', '\n', '\0']),
        "invalid Git SSH host key record"
    );
    Ok(())
}

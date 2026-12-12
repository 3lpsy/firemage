use firemage_orm::file_assets;
use sea_orm::{ConnectionTrait, QueryOrder, Set, TransactionTrait, prelude::*};

pub async fn file_assets(
    db: &DatabaseConnection,
    owner: &str,
) -> anyhow::Result<Vec<file_assets::Model>> {
    firemage_wire::ensure_asset_id(owner)?;
    Ok(file_assets::Entity::find()
        .filter(file_assets::Column::OwnerId.eq(owner))
        .order_by_asc(file_assets::Column::Alias)
        .all(db)
        .await?)
}
pub async fn file_asset(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
) -> anyhow::Result<file_assets::Model> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(id)?;
    file_assets::Entity::find_by_id(id)
        .filter(file_assets::Column::OwnerId.eq(owner))
        .one(db)
        .await?
        .ok_or_else(|| crate::NotFound("asset").into())
}
pub async fn insert_file_asset(
    db: &impl ConnectionTrait,
    row: file_assets::Model,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(&row.owner_id)?;
    firemage_wire::ensure_asset_id(&row.id)?;
    firemage_wire::FileAssetUpload {
        alias: row.alias.clone(),
        filename: row.filename.clone(),
    }
    .validate()?;
    if let Some(name) = &row.storage_name {
        firemage_wire::FileAssetUpload {
            alias: row.alias.clone(),
            filename: name.clone(),
        }
        .validate()?;
    }
    ensure_content_metadata(row.size_bytes, &row.sha256)?;
    file_assets::Entity::insert(file_assets::ActiveModel {
        id: Set(row.id),
        owner_id: Set(row.owner_id),
        alias: Set(row.alias),
        filename: Set(row.filename),
        storage_name: Set(row.storage_name),
        size_bytes: Set(row.size_bytes),
        sha256: Set(row.sha256),
        created_at: Set(row.created_at),
        updated_at: Set(row.updated_at),
    })
    .exec(db)
    .await?;
    Ok(())
}
pub async fn all_file_asset_storage_names(db: &DatabaseConnection) -> anyhow::Result<Vec<String>> {
    Ok(file_assets::Entity::find()
        .all(db)
        .await?
        .into_iter()
        .map(|row| row.storage_name.unwrap_or(row.id))
        .collect())
}
pub async fn alias_file_asset(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
    alias: &str,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_alias(alias)?;
    let row = file_asset(db, owner, id).await?;
    let mut active: file_assets::ActiveModel = row.into();
    active.alias = Set(alias.into());
    active.update(db).await?;
    Ok(())
}
// Point an existing asset at replaced content; the ID, owner and alias never change.
pub async fn replace_file_asset(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
    content: ReplacedContent<'_>,
) -> anyhow::Result<()> {
    ensure_content_metadata(content.size_bytes, content.sha256)?;
    firemage_errors::ensure_state!(
        content.is_active.is_none_or(|active| active()),
        "asset refresh cancelled"
    );
    let tx = db.begin().await?;
    crate::reserve_secret_graph(&tx, owner).await?;
    if let Some(authorization) = content.authorization {
        authorization.ensure_current(&tx).await?;
    }
    crate::ensure_identity_asset_mutable(&tx, owner, id).await?;
    let row = file_asset(&tx, owner, id).await?;
    for filename in content.filename.into_iter().chain([content.storage_name]) {
        firemage_wire::FileAssetUpload {
            alias: row.alias.clone(),
            filename: filename.into(),
        }
        .validate()?;
    }
    let mut active: file_assets::ActiveModel = row.into();
    if let Some(filename) = content.filename {
        active.filename = Set(filename.into());
    }
    active.storage_name = Set(Some(content.storage_name.into()));
    active.size_bytes = Set(content.size_bytes);
    active.sha256 = Set(content.sha256.into());
    active.updated_at = Set(content.updated_at);
    active.update(&tx).await?;
    crate::set_resource_source(
        &tx,
        firemage_wire::ResourceSourceKind::FileAsset,
        id,
        owner,
        content.expected_source,
        content.source,
    )
    .await?;
    if let Some(keys) = content.host_keys {
        crate::replace_asset_host_keys(&tx, owner, id, keys).await?;
    }
    firemage_errors::ensure_state!(
        content.is_active.is_none_or(|active| active()),
        "asset refresh cancelled"
    );
    tx.commit().await?;
    Ok(())
}
/// New content of an asset; `storage_name` is the catalog file already holding the bytes.
pub struct ReplacedContent<'a> {
    pub is_active: Option<&'a (dyn Fn() -> bool + Sync)>,
    pub host_keys: Option<&'a [firemage_orm::asset_host_keys::Model]>,
    pub authorization: Option<&'a crate::ResourceAuthorization>,
    pub source: Option<&'a firemage_wire::RemoteResourceSource>,
    pub expected_source: Option<&'a firemage_orm::resource_sources::Model>,
    pub filename: Option<&'a str>,
    pub storage_name: &'a str,
    pub size_bytes: i64,
    pub sha256: &'a str,
    pub updated_at: i64,
}
fn ensure_content_metadata(size_bytes: i64, sha256: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        size_bytes >= 0 && sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid asset metadata"
    );
    Ok(())
}
pub async fn delete_file_asset(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
) -> anyhow::Result<()> {
    let tx = db.begin().await?;
    file_asset(&tx, owner, id).await?;
    crate::ensure_identity_asset_mutable(&tx, owner, id).await?;
    let source =
        crate::resource_source(&tx, firemage_wire::ResourceSourceKind::FileAsset, id).await?;
    crate::set_resource_source(
        &tx,
        firemage_wire::ResourceSourceKind::FileAsset,
        id,
        owner,
        source.as_ref(),
        None,
    )
    .await?;
    crate::replace_asset_host_keys(&tx, owner, id, &[]).await?;
    file_assets::Entity::delete_many()
        .filter(file_assets::Column::Id.eq(id))
        .filter(file_assets::Column::OwnerId.eq(owner))
        .exec(&tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn insert_file_asset_with_source(
    db: &DatabaseConnection,
    row: file_assets::Model,
    source: Option<&firemage_wire::RemoteResourceSource>,
    authorization: Option<&crate::ResourceAuthorization>,
) -> anyhow::Result<()> {
    insert_file_asset_with_source_and_trust(db, row, source, authorization, &[]).await
}

pub async fn insert_file_asset_with_source_and_trust(
    db: &DatabaseConnection,
    row: file_assets::Model,
    source: Option<&firemage_wire::RemoteResourceSource>,
    authorization: Option<&crate::ResourceAuthorization>,
    host_keys: &[firemage_orm::asset_host_keys::Model],
) -> anyhow::Result<()> {
    let tx = db.begin().await?;
    crate::reserve_secret_graph(&tx, &row.owner_id).await?;
    if let Some(authorization) = authorization {
        authorization.ensure_current(&tx).await?;
    }
    insert_file_asset(&tx, row.clone()).await?;
    crate::set_resource_source(
        &tx,
        firemage_wire::ResourceSourceKind::FileAsset,
        &row.id,
        &row.owner_id,
        None,
        source,
    )
    .await?;
    if !host_keys.is_empty() {
        crate::replace_asset_host_keys(&tx, &row.owner_id, &row.id, host_keys).await?;
    }
    tx.commit().await?;
    Ok(())
}

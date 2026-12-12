use firemage_orm::mounts;
use firemage_wire::{MountDefinition, MountUpdate};
use sea_orm::{ConnectionTrait, QueryOrder, Set, TransactionTrait, prelude::*};
use std::collections::BTreeSet;

pub async fn mount_owned(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
) -> anyhow::Result<mounts::Model> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(id)?;
    mounts::Entity::find_by_id(id)
        .filter(mounts::Column::OwnerId.eq(owner))
        .one(db)
        .await?
        .ok_or_else(|| crate::NotFound("mount").into())
}

pub async fn mounts_owned(
    db: &impl ConnectionTrait,
    owner: &str,
) -> anyhow::Result<Vec<mounts::Model>> {
    firemage_wire::ensure_asset_id(owner)?;
    Ok(mounts::Entity::find()
        .filter(mounts::Column::OwnerId.eq(owner))
        .order_by_asc(mounts::Column::Name)
        .all(db)
        .await?)
}

pub async fn mounts_all(db: &impl ConnectionTrait) -> anyhow::Result<Vec<mounts::Model>> {
    Ok(mounts::Entity::find().all(db).await?)
}

pub async fn insert_mount(
    db: &DatabaseConnection,
    owner: &str,
    definition: &MountDefinition,
    source_identity: &str,
) -> anyhow::Result<mounts::Model> {
    firemage_wire::ensure_asset_id(owner)?;
    definition
        .ensure_valid()
        .map_err(|error| firemage_errors::invalid!("{error}"))?;
    let tx = db.begin().await?;
    ensure_dependencies(&tx, owner, definition).await?;
    let row = mounts::ActiveModel {
        id: Set(uuid::Uuid::new_v4().to_string()),
        owner_id: Set(owner.into()),
        name: Set(definition.name.clone()),
        revision: Set(1),
        spec: Set(serde_json::to_string(definition)?),
        source_identity: Set(source_identity.into()),
    }
    .insert(&tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// `stopped` holds the referencing VMs the caller verified stopped under their locks.
pub async fn update_mount(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
    input: &MountUpdate,
    source_identity: &str,
    stopped: &BTreeSet<String>,
) -> anyhow::Result<mounts::Model> {
    input
        .definition
        .ensure_valid()
        .map_err(|error| firemage_errors::invalid!("{error}"))?;
    let revision = i64::try_from(input.revision)?;
    firemage_errors::ensure_valid!(
        revision > 0 && revision < i64::MAX,
        "invalid mount revision"
    );
    let tx = db.begin().await?;
    ensure_dependencies(&tx, owner, &input.definition).await?;
    mount_owned(&tx, owner, id).await?;
    super::ensure_mount_references_within(&tx, id, stopped).await?;
    let result = mounts::Entity::update_many()
        .col_expr(
            mounts::Column::Name,
            Expr::value(input.definition.name.clone()),
        )
        .col_expr(
            mounts::Column::Spec,
            Expr::value(serde_json::to_string(&input.definition)?),
        )
        .col_expr(mounts::Column::SourceIdentity, Expr::value(source_identity))
        .col_expr(mounts::Column::Revision, Expr::value(revision + 1))
        .filter(mounts::Column::Id.eq(id))
        .filter(mounts::Column::OwnerId.eq(owner))
        .filter(mounts::Column::Revision.eq(revision))
        .exec(&tx)
        .await?;
    if result.rows_affected != 1 {
        return Err(crate::CatalogRevisionConflict.into());
    }
    let row = mount_owned(&tx, owner, id).await?;
    tx.commit().await?;
    Ok(row)
}

pub async fn delete_mount(db: &DatabaseConnection, owner: &str, id: &str) -> anyhow::Result<()> {
    let tx = db.begin().await?;
    mount_owned(&tx, owner, id).await?;
    if !super::mount_references(&tx, id).await?.is_empty() {
        return Err(crate::CatalogInUse.into());
    }
    mounts::Entity::delete_by_id(id).exec(&tx).await?;
    tx.commit().await?;
    Ok(())
}

async fn ensure_dependencies(
    db: &impl ConnectionTrait,
    owner: &str,
    definition: &MountDefinition,
) -> anyhow::Result<()> {
    if let firemage_wire::MountSource::S3 {
        credential_provider,
        connection,
        upstream_proxy,
        ..
    } = &definition.source
    {
        crate::reserve_secret_graph(db, owner).await?;
        crate::credential_provider(db, owner, credential_provider).await?;
        let proxy = match connection.as_ref().map(|connection| &connection.route) {
            Some(firemage_wire::OutboundRoute::Proxy { proxy }) => Some(proxy.as_str()),
            Some(firemage_wire::OutboundRoute::Direct) => None,
            None => upstream_proxy.as_deref(),
        };
        if let Some(proxy) = proxy {
            crate::upstream_proxy(db, owner, proxy).await?;
        }
    }
    Ok(())
}

use firemage_orm::{mount_grants, mounts};
use sea_orm::{ConnectionTrait, Set, TransactionTrait, prelude::*};

pub async fn mount_for_use(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
    write: bool,
) -> anyhow::Result<mounts::Model> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(id)?;
    let row = mounts::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or(crate::NotFound("mount"))?;
    if row.owner_id != owner {
        let grant = mount_grants::Entity::find()
            .filter(mount_grants::Column::MountId.eq(id))
            .filter(mount_grants::Column::UserId.eq(owner))
            .one(db)
            .await?
            .ok_or(crate::NotFound("mount"))?;
        firemage_errors::ensure_permitted!(
            !write || grant.write,
            "mount write permission required"
        );
    }
    Ok(row)
}

pub async fn mounts_available(
    db: &impl ConnectionTrait,
    owner: &str,
) -> anyhow::Result<Vec<mounts::Model>> {
    firemage_wire::ensure_asset_id(owner)?;
    let mut rows = super::mounts_owned(db, owner).await?;
    for grant in mount_grants::Entity::find()
        .filter(mount_grants::Column::UserId.eq(owner))
        .all(db)
        .await?
    {
        if !rows.iter().any(|r| r.id == grant.mount_id) {
            rows.push(mount_for_use(db, owner, &grant.mount_id, false).await?);
        }
    }
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(rows)
}

pub async fn is_mount_writable(
    db: &impl ConnectionTrait,
    viewer: &str,
    id: &str,
) -> anyhow::Result<bool> {
    let row = mount_for_use(db, viewer, id, false).await?;
    if row.owner_id == viewer {
        return Ok(true);
    }
    Ok(mount_grants::Entity::find()
        .filter(mount_grants::Column::MountId.eq(id))
        .filter(mount_grants::Column::UserId.eq(viewer))
        .one(db)
        .await?
        .is_some_and(|grant| grant.write))
}

pub async fn set_mount_grant(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
    input: &firemage_wire::MountGrant,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(&input.user_id)?;
    let tx = db.begin().await?;
    super::mount_owned(&tx, owner, id).await?;
    firemage_errors::ensure_valid!(
        input.user_id != owner,
        "the mount owner already has full access"
    );
    firemage_orm::users::Entity::find_by_id(&input.user_id)
        .one(&tx)
        .await?
        .ok_or(crate::NotFound("user"))?;
    // Runtime drains affected live streams after the permission transaction commits.
    mount_grants::Entity::delete_many()
        .filter(mount_grants::Column::MountId.eq(id))
        .filter(mount_grants::Column::UserId.eq(&input.user_id))
        .exec(&tx)
        .await?;
    mount_grants::ActiveModel {
        id: Set(uuid::Uuid::new_v4().to_string()),
        mount_id: Set(id.into()),
        user_id: Set(input.user_id.clone()),
        write: Set(input.write),
    }
    .insert(&tx)
    .await?;
    if !input.write {
        super::detach::detach_grantee(&tx, id, &input.user_id, true).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn revoke_mount_grant(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
    user: &str,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(user)?;
    let tx = db.begin().await?;
    super::mount_owned(&tx, owner, id).await?;
    mount_grants::Entity::delete_many()
        .filter(mount_grants::Column::MountId.eq(id))
        .filter(mount_grants::Column::UserId.eq(user))
        .exec(&tx)
        .await?;
    super::detach::detach_grantee(&tx, id, user, false).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn mount_grants(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
) -> anyhow::Result<Vec<firemage_wire::MountGrant>> {
    super::mount_owned(db, owner, id).await?;
    Ok(mount_grants::Entity::find()
        .filter(mount_grants::Column::MountId.eq(id))
        .all(db)
        .await?
        .into_iter()
        .map(|row| firemage_wire::MountGrant {
            user_id: row.user_id,
            write: row.write,
        })
        .collect())
}

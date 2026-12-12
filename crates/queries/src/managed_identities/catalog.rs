use firemage_orm::{
    managed_identities as identities, managed_identity_bindings as bindings,
    managed_identity_revisions as revisions, managed_private_material as material,
};
use firemage_wire::{IdentityPurpose, IdentityRevision, IdentityUpdate};
use sea_orm::{ConnectionTrait, QueryOrder, Set, TransactionTrait, prelude::*};

pub async fn managed_identity(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
) -> anyhow::Result<identities::Model> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(id)?;
    identities::Entity::find_by_id(id)
        .filter(identities::Column::OwnerId.eq(owner))
        .one(db)
        .await?
        .ok_or_else(|| crate::NotFound("credential").into())
}
pub async fn managed_identities(
    db: &impl ConnectionTrait,
    owner: &str,
) -> anyhow::Result<Vec<identities::Model>> {
    firemage_wire::ensure_asset_id(owner)?;
    Ok(identities::Entity::find()
        .filter(identities::Column::OwnerId.eq(owner))
        .order_by_asc(identities::Column::Alias)
        .all(db)
        .await?)
}
pub async fn managed_identity_revision(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
    revision: u64,
) -> anyhow::Result<revisions::Model> {
    managed_identity(db, owner, id).await?;
    revisions::Entity::find_by_id((owner.to_owned(), id.to_owned(), i64::try_from(revision)?))
        .one(db)
        .await?
        .ok_or_else(|| crate::NotFound("credential revision").into())
}
pub struct NewManagedIdentity<'a> {
    pub id: &'a str,
    pub alias: &'a str,
    pub description: &'a str,
    pub purpose: IdentityPurpose,
    pub metadata: &'a IdentityRevision,
    pub ciphertext: String,
}
pub async fn insert_managed_identity(
    db: &DatabaseConnection,
    owner: &str,
    input: NewManagedIdentity<'_>,
) -> anyhow::Result<identities::Model> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(input.id)?;
    firemage_wire::ensure_identity_alias(input.alias)?;
    firemage_wire::ensure_identity_text(input.description, 2048, "description")?;
    anyhow::ensure!(
        input.metadata.revision == 1,
        "first credential revision must be 1"
    );
    let tx = db.begin().await?;
    let row = identities::ActiveModel {
        id: Set(input.id.into()),
        owner_id: Set(owner.into()),
        alias: Set(input.alias.into()),
        description: Set(input.description.into()),
        purpose: Set(input.purpose.as_str().into()),
        enabled: Set(true),
        generation: Set(1),
        active_revision: Set(1),
        created_at: Set(crate::now()),
    }
    .insert(&tx)
    .await?;
    insert_revision(&tx, owner, input.id, input.metadata).await?;
    super::insert_identity_material(&tx, owner, input.id, 1, input.purpose, input.ciphertext)
        .await?;
    tx.commit().await?;
    Ok(row)
}
async fn insert_revision(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
    metadata: &IdentityRevision,
) -> anyhow::Result<()> {
    let revision = i64::try_from(metadata.revision)?;
    firemage_errors::ensure_valid!(revision > 0, "invalid credential revision");
    revisions::ActiveModel {
        owner_id: Set(owner.into()),
        identity_id: Set(id.into()),
        revision: Set(revision),
        metadata: Set(serde_json::to_string(metadata)?),
        revoked: Set(false),
    }
    .insert(db)
    .await?;
    super::insert_identity_public_references(
        db,
        owner,
        id,
        metadata.revision,
        &metadata.public_material,
    )
    .await
}
pub struct IdentityRotation<'a> {
    pub generation: u64,
    pub metadata: &'a IdentityRevision,
    pub ciphertext: String,
    pub alias: &'a str,
    pub description: &'a str,
}

pub async fn rotate_managed_identity(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
    input: IdentityRotation<'_>,
) -> anyhow::Result<identities::Model> {
    let IdentityRotation {
        generation,
        metadata,
        ciphertext,
        alias,
        description,
    } = input;
    firemage_wire::ensure_identity_alias(alias)?;
    firemage_wire::ensure_identity_text(description, 2048, "description")?;
    let tx = db.begin().await?;
    let row = managed_identity(&tx, owner, id).await?;
    firemage_errors::ensure_valid!(
        metadata.revision == u64::try_from(row.active_revision)? + 1,
        "invalid new credential revision"
    );
    let expected = checked_generation(generation)?;
    let updated = identities::Entity::update_many()
        .col_expr(identities::Column::Alias, Expr::value(alias))
        .col_expr(identities::Column::Description, Expr::value(description))
        .col_expr(
            identities::Column::ActiveRevision,
            Expr::value(i64::try_from(metadata.revision)?),
        )
        .col_expr(identities::Column::Generation, Expr::value(expected + 1))
        .filter(identities::Column::Id.eq(id))
        .filter(identities::Column::OwnerId.eq(owner))
        .filter(identities::Column::Generation.eq(expected))
        .exec(&tx)
        .await?;
    if updated.rows_affected != 1 {
        return Err(crate::CatalogRevisionConflict.into());
    }
    let purpose: IdentityPurpose = serde_json::from_value(serde_json::Value::String(row.purpose))?;
    insert_revision(&tx, owner, id, metadata).await?;
    super::insert_identity_material(&tx, owner, id, metadata.revision, purpose, ciphertext).await?;
    revisions::Entity::update_many()
        .col_expr(revisions::Column::Revoked, Expr::value(true))
        .filter(revisions::Column::OwnerId.eq(owner))
        .filter(revisions::Column::IdentityId.eq(id))
        .filter(revisions::Column::Revision.lt(i64::try_from(metadata.revision)?))
        .exec(&tx)
        .await?;
    let row = managed_identity(&tx, owner, id).await?;
    tx.commit().await?;
    Ok(row)
}
pub async fn update_managed_identity(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
    input: &IdentityUpdate,
) -> anyhow::Result<identities::Model> {
    firemage_wire::ensure_identity_alias(&input.alias)?;
    firemage_wire::ensure_identity_text(&input.description, 2048, "description")?;
    let generation = checked_generation(input.generation)?;
    let tx = db.begin().await?;
    managed_identity(&tx, owner, id).await?;
    let changed = identities::Entity::update_many()
        .col_expr(identities::Column::Alias, Expr::value(input.alias.clone()))
        .col_expr(
            identities::Column::Description,
            Expr::value(input.description.clone()),
        )
        .col_expr(identities::Column::Enabled, Expr::value(input.enabled))
        .col_expr(identities::Column::Generation, Expr::value(generation + 1))
        .filter(identities::Column::Id.eq(id))
        .filter(identities::Column::OwnerId.eq(owner))
        .filter(identities::Column::Generation.eq(generation))
        .exec(&tx)
        .await?;
    if changed.rows_affected != 1 {
        return Err(crate::CatalogRevisionConflict.into());
    }
    let row = managed_identity(&tx, owner, id).await?;
    tx.commit().await?;
    Ok(row)
}
pub async fn delete_managed_identity(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
) -> anyhow::Result<()> {
    let tx = db.begin().await?;
    managed_identity(&tx, owner, id).await?;
    firemage_errors::ensure_state!(
        bindings::Entity::find()
            .filter(bindings::Column::OwnerId.eq(owner))
            .filter(bindings::Column::IdentityId.eq(id))
            .count(&tx)
            .await?
            == 0,
        "credential is granted to VMs; revoke access before deleting it"
    );
    super::remove_identity_public_references(&tx, owner, id).await?;
    material::Entity::delete_many()
        .filter(material::Column::OwnerId.eq(owner))
        .filter(material::Column::IdentityId.eq(id))
        .exec(&tx)
        .await?;
    revisions::Entity::delete_many()
        .filter(revisions::Column::OwnerId.eq(owner))
        .filter(revisions::Column::IdentityId.eq(id))
        .exec(&tx)
        .await?;
    identities::Entity::delete_many()
        .filter(identities::Column::OwnerId.eq(owner))
        .filter(identities::Column::Id.eq(id))
        .exec(&tx)
        .await?;
    tx.commit().await?;
    Ok(())
}
pub(super) fn checked_generation(value: u64) -> anyhow::Result<i64> {
    let value = i64::try_from(value)?;
    anyhow::ensure!(
        value > 0 && value < i64::MAX,
        "invalid credential generation"
    );
    Ok(value)
}

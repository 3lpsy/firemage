use firemage_orm::managed_private_material as material;
use sea_orm::{ConnectionTrait, Set, prelude::*};

/// Private rows are separate from generic secrets, and are always insert-only.
pub async fn insert_identity_material(
    db: &impl ConnectionTrait,
    owner: &str,
    identity: &str,
    revision: u64,
    purpose: firemage_wire::IdentityPurpose,
    ciphertext: String,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(identity)?;
    let revision = i64::try_from(revision)?;
    firemage_errors::ensure_valid!(revision > 0, "invalid credential revision");
    let identity_row = super::managed_identity(db, owner, identity).await?;
    firemage_errors::ensure_valid!(
        identity_row.purpose == purpose.as_str(),
        "credential purpose cannot change"
    );
    material::ActiveModel {
        owner_id: Set(owner.into()),
        identity_id: Set(identity.into()),
        revision: Set(revision),
        purpose: Set(purpose.as_str().into()),
        ciphertext: Set(ciphertext),
    }
    .insert(db)
    .await?;
    Ok(())
}
pub async fn identity_material(
    db: &impl ConnectionTrait,
    owner: &str,
    identity: &str,
    revision: u64,
    purpose: firemage_wire::IdentityPurpose,
) -> anyhow::Result<material::Model> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(identity)?;
    material::Entity::find_by_id((
        owner.to_owned(),
        identity.to_owned(),
        i64::try_from(revision)?,
    ))
    .filter(material::Column::Purpose.eq(purpose.as_str()))
    .one(db)
    .await?
    .ok_or_else(|| crate::NotFound("credential material").into())
}

use firemage_orm::{file_assets, managed_public_references as references};
use sea_orm::{ConnectionTrait, QueryOrder, Set, prelude::*};

pub async fn identity_asset_referrers(
    db: &impl ConnectionTrait,
    owner: &str,
    asset: &str,
) -> anyhow::Result<Vec<String>> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(asset)?;
    Ok(references::Entity::find()
        .filter(references::Column::OwnerId.eq(owner))
        .filter(references::Column::AssetId.eq(asset))
        .order_by_asc(references::Column::ResourceId)
        .all(db)
        .await?
        .into_iter()
        .map(|row| {
            format!(
                "credential or server trust {} revision {}",
                row.resource_id, row.revision
            )
        })
        .collect())
}
pub async fn ensure_identity_asset_mutable(
    db: &impl ConnectionTrait,
    owner: &str,
    asset: &str,
) -> anyhow::Result<()> {
    let uses = identity_asset_referrers(db, owner, asset).await?;
    if !uses.is_empty() {
        return Err(anyhow::Error::new(crate::CatalogInUse).context(format!(
            "asset is protected by {}; rotate its credential or update server trust instead",
            uses.join(", ")
        )));
    }
    Ok(())
}
// The caller publishes these references in the same transaction as its revision.
pub async fn insert_identity_public_references(
    db: &impl ConnectionTrait,
    owner: &str,
    resource: &str,
    revision: u64,
    public: &[firemage_wire::PublicMaterial],
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(resource)?;
    firemage_errors::ensure_valid!(public.len() <= 34, "too many public credential assets");
    for reference in public {
        firemage_wire::ensure_asset_id(&reference.asset_id)?;
        firemage_wire::ensure_identity_text(&reference.role, 32, "material role")?;
        let asset = file_assets::Entity::find_by_id(&reference.asset_id)
            .filter(file_assets::Column::OwnerId.eq(owner))
            .one(db)
            .await?
            .ok_or(crate::NotFound("credential public asset"))?;
        firemage_errors::ensure_state!(
            asset.sha256 == reference.sha256,
            "public credential asset changed; import it again"
        );
        references::ActiveModel {
            owner_id: Set(owner.into()),
            resource_id: Set(resource.into()),
            revision: Set(i64::try_from(revision)?),
            asset_id: Set(reference.asset_id.clone()),
            role: Set(reference.role.clone()),
            sha256: Set(reference.sha256.clone()),
        }
        .insert(db)
        .await?;
    }
    Ok(())
}
pub async fn remove_identity_public_references(
    db: &impl ConnectionTrait,
    owner: &str,
    resource: &str,
) -> anyhow::Result<()> {
    references::Entity::delete_many()
        .filter(references::Column::OwnerId.eq(owner))
        .filter(references::Column::ResourceId.eq(resource))
        .exec(db)
        .await?;
    Ok(())
}

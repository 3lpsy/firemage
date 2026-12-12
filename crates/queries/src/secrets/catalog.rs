use firemage_orm::secrets;
use sea_orm::sea_query::ExprTrait;
use sea_orm::{QueryOrder, Set, TransactionTrait, prelude::*, sea_query::OnConflict};

pub async fn put_secret(
    db: &DatabaseConnection,
    owner: &str,
    name: &str,
    ciphertext: String,
) -> anyhow::Result<secrets::Model> {
    put_secret_if_revision(db, owner, name, ciphertext, None).await
}

pub async fn put_secret_if_revision(
    db: &DatabaseConnection,
    owner: &str,
    name: &str,
    ciphertext: String,
    revision: Option<u64>,
) -> anyhow::Result<secrets::Model> {
    firemage_wire::ensure_name(name)?;
    let tx = db.begin().await?;
    crate::reserve_secret_graph(&tx, owner).await?;
    let previous = secrets::Entity::find_by_id((owner.to_owned(), name.to_owned()))
        .one(&tx)
        .await?;
    if let Some(expected) = revision
        && previous
            .as_ref()
            .and_then(|row| u64::try_from(row.revision).ok())
            != Some(expected)
    {
        return Err(crate::CatalogRevisionConflict.into());
    }
    if let Some(previous) = previous {
        anyhow::ensure!(previous.revision < i64::MAX, "secret revision exhausted");
    }
    let updated_at = crate::now();
    secrets::Entity::insert(secrets::ActiveModel {
        owner_id: Set(owner.into()),
        name: Set(name.into()),
        ciphertext: Set(ciphertext),
        updated_at: Set(updated_at),
        source: Set(None),
        revision: Set(1),
        incarnation: Set(uuid::Uuid::new_v4().to_string()),
    })
    .on_conflict(
        OnConflict::columns([secrets::Column::OwnerId, secrets::Column::Name])
            .update_columns([
                secrets::Column::Ciphertext,
                secrets::Column::UpdatedAt,
                secrets::Column::Source,
            ])
            .value(
                secrets::Column::Revision,
                Expr::col(secrets::Column::Revision).add(1),
            )
            .to_owned(),
    )
    .exec_without_returning(&tx)
    .await?;
    let row = secret(&tx, owner, name).await?;
    tx.commit().await?;
    Ok(row)
}

pub async fn secret(
    db: &impl sea_orm::ConnectionTrait,
    owner: &str,
    name: &str,
) -> anyhow::Result<secrets::Model> {
    secrets::Entity::find_by_id((owner.to_owned(), name.to_owned()))
        .one(db)
        .await?
        .ok_or_else(|| crate::NotFound("secret").into())
}
pub async fn secrets(
    db: &impl sea_orm::ConnectionTrait,
    owner: &str,
) -> anyhow::Result<Vec<secrets::Model>> {
    Ok(secrets::Entity::find()
        .filter(secrets::Column::OwnerId.eq(owner))
        .order_by_asc(secrets::Column::Name)
        .all(db)
        .await?)
}
pub async fn delete_secret(
    db: &DatabaseConnection,
    owner: &str,
    name: &str,
) -> anyhow::Result<bool> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_name(name)?;
    let tx = db.begin().await?;
    crate::reserve_secret_graph(&tx, owner).await?;
    let referrers = super::secret_referrers(&tx, owner, name).await?;
    if !referrers.is_empty() {
        let detail = format!("secret {name} is used by {}", referrers.join(", "));
        return Err(anyhow::Error::new(crate::CatalogInUse).context(detail));
    }
    let changed = secrets::Entity::delete_by_id((owner.to_owned(), name.to_owned()))
        .exec(&tx)
        .await?
        .rows_affected
        == 1;
    tx.commit().await?;
    Ok(changed)
}

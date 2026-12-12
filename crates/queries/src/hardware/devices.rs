use firemage_orm::{hardware_devices as devices, vm_hardware};
use firemage_wire::{HardwareGrants, HardwareIdentity, HardwareLifetime};
use sea_orm::{ConnectionTrait, QueryOrder, Set, TransactionTrait, prelude::*};

pub async fn hardware_devices(
    db: &impl ConnectionTrait,
    owner: Option<&str>,
) -> anyhow::Result<Vec<devices::Model>> {
    let mut query = devices::Entity::find().order_by_asc(devices::Column::Alias);
    if let Some(owner) = owner {
        firemage_wire::ensure_asset_id(owner)?;
        let rows = vm_hardware::Entity::find()
            .filter(vm_hardware::Column::OwnerId.eq(owner))
            .all(db)
            .await?;
        let mut ids = Vec::new();
        for row in rows {
            if super::grants::is_current_owner(db, owner, &row.vm_id).await? {
                let document: HardwareGrants = serde_json::from_str(&row.desired)?;
                ids.extend(document.grants.into_iter().map(|g| g.device.to_string()));
            }
        }
        query = query.filter(devices::Column::Id.is_in(ids));
    }
    Ok(query.all(db).await?)
}

pub async fn hardware_device(
    db: &impl ConnectionTrait,
    owner: Option<&str>,
    id: &str,
) -> anyhow::Result<devices::Model> {
    firemage_wire::ensure_asset_id(id)?;
    hardware_devices(db, owner)
        .await?
        .into_iter()
        .find(|row| row.id == id)
        .ok_or_else(|| crate::NotFound("hardware device").into())
}

/// The runtime supplies only an observation resolved under its current backend epoch.
pub async fn insert_hardware_device(
    db: &impl ConnectionTrait,
    alias: &str,
    identity: &HardwareIdentity,
    lifetime: HardwareLifetime,
    observation: uuid::Uuid,
) -> anyhow::Result<devices::Model> {
    firemage_wire::ensure_hardware_alias(alias)?;
    identity.ensure_valid()?;
    anyhow::ensure!(!observation.is_nil(), "invalid hardware observation");
    let now = crate::now() * 1000;
    Ok(devices::ActiveModel {
        id: Set(uuid::Uuid::new_v4().to_string()),
        alias: Set(alias.into()),
        method: Set(serde_json::to_string(&identity.method())?),
        identity: Set(serde_json::to_string(identity)?),
        lifetime: Set(serde_json::to_string(&lifetime)?),
        observation: Set(observation.to_string()),
        revision: Set(1),
        created_at_ms: Set(now),
        updated_at_ms: Set(now),
    }
    .insert(db)
    .await?)
}

pub async fn rename_hardware_device(
    db: &DatabaseConnection,
    id: &str,
    revision: u64,
    alias: &str,
) -> anyhow::Result<devices::Model> {
    firemage_wire::ensure_asset_id(id)?;
    firemage_wire::ensure_hardware_alias(alias)?;
    let revision = i64::try_from(revision)?;
    firemage_errors::ensure_valid!(
        revision > 0 && revision < i64::MAX,
        "invalid hardware revision"
    );
    let result = devices::Entity::update_many()
        .col_expr(devices::Column::Alias, Expr::value(alias))
        .col_expr(devices::Column::Revision, Expr::value(revision + 1))
        .col_expr(
            devices::Column::UpdatedAtMs,
            Expr::value(crate::now() * 1000),
        )
        .filter(devices::Column::Id.eq(id))
        .filter(devices::Column::Revision.eq(revision))
        .exec(db)
        .await?;
    if result.rows_affected != 1 {
        return Err(crate::CatalogRevisionConflict.into());
    }
    hardware_device(db, None, id).await
}

pub async fn delete_hardware_device(
    db: &DatabaseConnection,
    id: &str,
    revision: u64,
) -> anyhow::Result<()> {
    let tx = db.begin().await?;
    let row = hardware_device(&tx, None, id).await?;
    if u64::try_from(row.revision)? != revision {
        return Err(crate::CatalogRevisionConflict.into());
    }
    for binding in vm_hardware::Entity::find().all(&tx).await? {
        let document: HardwareGrants = serde_json::from_str(&binding.desired)?;
        if document
            .grants
            .iter()
            .any(|grant| grant.device.to_string() == id)
        {
            return Err(crate::CatalogInUse.into());
        }
    }
    devices::Entity::delete_by_id(id).exec(&tx).await?;
    tx.commit().await?;
    Ok(())
}

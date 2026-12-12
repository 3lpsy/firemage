use firemage_orm::service_maps;
use firemage_wire::{ServiceListener, ServiceMapDefinition, ServiceMapUpdate};
use sea_orm::{ConnectionTrait, QueryOrder, Set, TransactionTrait, prelude::*};

pub async fn service_map(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
) -> anyhow::Result<service_maps::Model> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(id)?;
    service_maps::Entity::find_by_id(id)
        .filter(service_maps::Column::OwnerId.eq(owner))
        .one(db)
        .await?
        .ok_or_else(|| crate::NotFound("service map").into())
}

pub async fn service_maps(
    db: &impl ConnectionTrait,
    owner: &str,
) -> anyhow::Result<Vec<service_maps::Model>> {
    firemage_wire::ensure_asset_id(owner)?;
    Ok(service_maps::Entity::find()
        .filter(service_maps::Column::OwnerId.eq(owner))
        .order_by_asc(service_maps::Column::Alias)
        .all(db)
        .await?)
}

pub async fn service_maps_all(
    db: &impl ConnectionTrait,
) -> anyhow::Result<Vec<service_maps::Model>> {
    Ok(service_maps::Entity::find().all(db).await?)
}

pub async fn service_map_by_alias(
    db: &impl ConnectionTrait,
    owner: &str,
    alias: &str,
) -> anyhow::Result<service_maps::Model> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_alias(alias)?;
    service_maps::Entity::find()
        .filter(service_maps::Column::OwnerId.eq(owner))
        .filter(service_maps::Column::Alias.eq(alias))
        .one(db)
        .await?
        .ok_or_else(|| crate::NotFound("service map").into())
}

async fn ensure_bind_available(
    db: &impl ConnectionTrait,
    definition: &ServiceMapDefinition,
    current: Option<&str>,
) -> anyhow::Result<()> {
    let bind = definition.listener.bind();
    let transport = if matches!(definition.listener, ServiceListener::Udp { .. }) {
        "udp"
    } else {
        "tcp"
    };
    for row in service_maps::Entity::find()
        .filter(service_maps::Column::Transport.eq(transport))
        .filter(service_maps::Column::Port.eq(i32::from(bind.port)))
        .all(db)
        .await?
    {
        if current == Some(row.id.as_str()) {
            continue;
        }
        let address = row.address.parse::<std::net::IpAddr>()?.to_canonical();
        let proposed = bind.address.to_canonical();
        let conflict = address == proposed
            || (address.is_ipv4() == proposed.is_ipv4()
                && (address.is_unspecified() || proposed.is_unspecified()));
        firemage_errors::ensure_state!(!conflict, "service listener address is unavailable");
    }
    Ok(())
}

pub async fn insert_service_map(
    db: &DatabaseConnection,
    owner: &str,
    input: &firemage_wire::ServiceMapCreate,
) -> anyhow::Result<service_maps::Model> {
    insert_service_map_with_id(db, owner, &uuid::Uuid::new_v4().to_string(), input).await
}
pub async fn insert_service_map_with_id(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
    input: &firemage_wire::ServiceMapCreate,
) -> anyhow::Result<service_maps::Model> {
    firemage_wire::ensure_asset_id(id)?;
    let definition = &input.definition;
    firemage_wire::ensure_asset_id(owner)?;
    definition
        .ensure_valid()
        .map_err(|error| firemage_errors::invalid!("{error}"))?;
    let tx = db.begin().await?;
    ensure_service_secrets(&tx, owner, definition).await?;
    ensure_bind_available(&tx, definition, None).await?;
    let bind = definition.listener.bind();
    let row = service_maps::ActiveModel {
        id: Set(id.into()),
        owner_id: Set(owner.into()),
        alias: Set(definition.alias.clone()),
        revision: Set(1),
        spec: Set(serde_json::to_string(definition)?),
        transport: Set(
            if matches!(definition.listener, ServiceListener::Udp { .. }) {
                "udp"
            } else {
                "tcp"
            }
            .into(),
        ),
        address: Set(bind.address.to_string()),
        port: Set(i32::from(bind.port)),
    }
    .insert(&tx)
    .await?;
    super::bindings::replace_bindings(&tx, owner, &row.id, &input.bindings).await?;
    tx.commit().await?;
    Ok(row)
}

pub async fn update_service_map(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
    input: &ServiceMapUpdate,
) -> anyhow::Result<service_maps::Model> {
    input
        .definition
        .ensure_valid()
        .map_err(|error| firemage_errors::invalid!("{error}"))?;
    let revision = i64::try_from(input.revision)?;
    firemage_errors::ensure_valid!(
        revision > 0 && revision < i64::MAX,
        "invalid service map revision"
    );
    let tx = db.begin().await?;
    service_map(&tx, owner, id).await?;
    ensure_service_secrets(&tx, owner, &input.definition).await?;
    ensure_bind_available(&tx, &input.definition, Some(id)).await?;
    for reference in super::service_map_references(&tx, owner, id)
        .await?
        .into_iter()
        .filter(|_| input.bindings.is_none())
    {
        let route = input
            .definition
            .routes
            .iter()
            .find(|route| route.id == reference.route_id)
            .ok_or_else(|| firemage_errors::conflict!("detach service route before removing it"))?;
        let row = firemage_orm::vms::Entity::find_by_id(&reference.vm_id)
            .filter(firemage_orm::vms::Column::OwnerId.eq(owner))
            .one(&tx)
            .await?
            .ok_or(crate::NotFound("VM"))?;
        let spec: firemage_wire::VmSpec = serde_json::from_str(&row.spec)?;
        spec.network
            .as_ref()
            .ok_or_else(|| firemage_errors::invalid!("service requires a managed network"))?
            .ensure_service_family(route.guest_family)?;
    }
    let bind = input.definition.listener.bind();
    let changed = service_maps::Entity::update_many()
        .col_expr(
            service_maps::Column::Alias,
            Expr::value(input.definition.alias.clone()),
        )
        .col_expr(
            service_maps::Column::Spec,
            Expr::value(serde_json::to_string(&input.definition)?),
        )
        .col_expr(service_maps::Column::Revision, Expr::value(revision + 1))
        .col_expr(
            service_maps::Column::Address,
            Expr::value(bind.address.to_string()),
        )
        .col_expr(
            service_maps::Column::Port,
            Expr::value(i32::from(bind.port)),
        )
        .col_expr(
            service_maps::Column::Transport,
            Expr::value(
                if matches!(input.definition.listener, ServiceListener::Udp { .. }) {
                    "udp"
                } else {
                    "tcp"
                },
            ),
        )
        .filter(service_maps::Column::Id.eq(id))
        .filter(service_maps::Column::OwnerId.eq(owner))
        .filter(service_maps::Column::Revision.eq(revision))
        .exec(&tx)
        .await?;
    if changed.rows_affected != 1 {
        return Err(crate::CatalogRevisionConflict.into());
    }
    let row = service_map(&tx, owner, id).await?;
    if let Some(bindings) = &input.bindings {
        super::bindings::replace_bindings(&tx, owner, id, bindings).await?;
    }
    tx.commit().await?;
    Ok(row)
}

pub async fn delete_service_map(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
    revision: u64,
) -> anyhow::Result<()> {
    let tx = db.begin().await?;
    let row = service_map(&tx, owner, id).await?;
    if u64::try_from(row.revision)? != revision {
        return Err(crate::CatalogRevisionConflict.into());
    }
    if !super::service_map_references(&tx, owner, id)
        .await?
        .is_empty()
    {
        return Err(crate::CatalogInUse.into());
    }
    service_maps::Entity::delete_by_id(id).exec(&tx).await?;
    tx.commit().await?;
    Ok(())
}

async fn ensure_service_secrets(
    db: &impl ConnectionTrait,
    owner: &str,
    definition: &ServiceMapDefinition,
) -> anyhow::Result<()> {
    for name in definition.secret_names() {
        firemage_errors::ensure_valid!(
            firemage_orm::secrets::Entity::find_by_id((owner.to_owned(), name.to_owned()))
                .one(db)
                .await?
                .is_some(),
            "service secret is unavailable"
        );
    }
    Ok(())
}

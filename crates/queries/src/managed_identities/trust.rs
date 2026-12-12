use firemage_orm::{managed_identity_bindings as bindings, managed_server_trust as trust};
use firemage_wire::ServerTrust;
use sea_orm::{ConnectionTrait, QueryOrder, Set, TransactionTrait, prelude::*};

pub async fn server_trust(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
) -> anyhow::Result<trust::Model> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(id)?;
    trust::Entity::find_by_id(id)
        .filter(trust::Column::OwnerId.eq(owner))
        .one(db)
        .await?
        .ok_or_else(|| crate::NotFound("server trust").into())
}
pub async fn server_trusts(
    db: &impl ConnectionTrait,
    owner: &str,
) -> anyhow::Result<Vec<trust::Model>> {
    firemage_wire::ensure_asset_id(owner)?;
    Ok(trust::Entity::find()
        .filter(trust::Column::OwnerId.eq(owner))
        .order_by_asc(trust::Column::Alias)
        .all(db)
        .await?)
}
pub async fn publish_server_trust(
    db: &DatabaseConnection,
    owner: &str,
    expected: u64,
    input: &ServerTrust,
) -> anyhow::Result<()> {
    publish_server_trust_with_event(db, owner, expected, input, None).await
}

// First-use enrollment and its audit record commit together.
pub async fn publish_server_trust_with_event(
    db: &DatabaseConnection,
    owner: &str,
    expected: u64,
    input: &ServerTrust,
    event: Option<&firemage_wire::IdentityEvent>,
) -> anyhow::Result<()> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(&input.id)?;
    firemage_wire::ensure_identity_alias(&input.alias)?;
    anyhow::ensure!(
        input.owner_id == owner
            && input.generation
                == expected
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("invalid trust generation"))?,
        "invalid server trust publication"
    );
    let generation = super::catalog::checked_generation(input.generation)?;
    let tx = db.begin().await?;
    if let Some(id) = input.configuration.proxy_id() {
        crate::upstream_proxy(&tx, owner, id).await?;
    }
    if expected == 0 {
        trust::ActiveModel {
            id: Set(input.id.clone()),
            owner_id: Set(owner.into()),
            alias: Set(input.alias.clone()),
            generation: Set(generation),
            spec: Set(serde_json::to_string(input)?),
        }
        .insert(&tx)
        .await?;
    } else {
        server_trust(&tx, owner, &input.id).await?;
        let changed = trust::Entity::update_many()
            .col_expr(trust::Column::Alias, Expr::value(input.alias.clone()))
            .col_expr(trust::Column::Generation, Expr::value(generation))
            .col_expr(
                trust::Column::Spec,
                Expr::value(serde_json::to_string(input)?),
            )
            .filter(trust::Column::OwnerId.eq(owner))
            .filter(trust::Column::Id.eq(&input.id))
            .filter(trust::Column::Generation.eq(i64::try_from(expected)?))
            .exec(&tx)
            .await?;
        if changed.rows_affected != 1 {
            return Err(crate::CatalogRevisionConflict.into());
        }
    }
    super::insert_identity_public_references(
        &tx,
        owner,
        &input.id,
        input.generation,
        &input.public_material,
    )
    .await?;
    if let Some(event) = event {
        super::events::record_identity_event_in(&tx, owner, event).await?;
    }
    tx.commit().await?;
    Ok(())
}
pub async fn delete_server_trust(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
) -> anyhow::Result<()> {
    let tx = db.begin().await?;
    server_trust(&tx, owner, id).await?;
    for row in bindings::Entity::find()
        .filter(bindings::Column::OwnerId.eq(owner))
        .all(&tx)
        .await?
    {
        let spec: firemage_wire::IdentityBindingInput = serde_json::from_str(&row.spec)?;
        firemage_errors::ensure_state!(
            !spec.ssh.is_some_and(|ssh| ssh.trust_id == id),
            "server trust is used by a VM credential binding; revoke access first"
        );
    }
    super::remove_identity_public_references(&tx, owner, id).await?;
    trust::Entity::delete_many()
        .filter(trust::Column::OwnerId.eq(owner))
        .filter(trust::Column::Id.eq(id))
        .exec(&tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

// Observations never replace trusted keys or increment their policy generation.
pub async fn observe_server_trust(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
    generation: u64,
    fingerprint: &str,
    verified: bool,
) -> anyhow::Result<()> {
    firemage_wire::ensure_identity_text(fingerprint, 128, "host fingerprint")?;
    let row = server_trust(db, owner, id).await?;
    if row.generation != i64::try_from(generation)? {
        return Err(crate::CatalogRevisionConflict.into());
    }
    let mut spec: ServerTrust = serde_json::from_str(&row.spec)?;
    spec.last_observed_at = Some(crate::now());
    spec.observed_fingerprint = Some(fingerprint.into());
    spec.status = if verified { "ready" } else { "conflict" }.into();
    spec.status_detail = (!verified).then(|| "The server presented an untrusted key. The approved keys have not changed. Verify the server fingerprint before replacing trust.".into());
    let changed = trust::Entity::update_many()
        .col_expr(
            trust::Column::Spec,
            Expr::value(serde_json::to_string(&spec)?),
        )
        .filter(trust::Column::OwnerId.eq(owner))
        .filter(trust::Column::Id.eq(id))
        .filter(trust::Column::Generation.eq(row.generation))
        .filter(trust::Column::Spec.eq(row.spec))
        .exec(db)
        .await?;
    if changed.rows_affected != 1 {
        return Err(crate::CatalogRevisionConflict.into());
    }
    Ok(())
}

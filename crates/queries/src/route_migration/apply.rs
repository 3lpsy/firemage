use super::RouteMigrationChanges;
use firemage_orm::{outbound_migration, upstream_proxies};
use sea_orm::{ConnectionTrait, Set, TransactionTrait, prelude::*};

pub async fn outbound_migration(
    db: &impl ConnectionTrait,
) -> anyhow::Result<Option<outbound_migration::Model>> {
    Ok(outbound_migration::Entity::find_by_id(1).one(db).await?)
}

/// Publishes route definitions and the pending-config marker in one transaction.
pub async fn apply_route_migration(
    db: &DatabaseConnection,
    changes: &RouteMigrationChanges,
    journal_digest: &str,
    config_digest: &str,
) -> anyhow::Result<()> {
    ensure_digest(journal_digest)?;
    ensure_digest(config_digest)?;
    anyhow::ensure!(
        changes.rows.len() <= 100_000
            && changes.proxies.len() <= 4096
            && changes.snapshots.len() <= 100_000,
        "route migration exceeds resource limit"
    );
    let tx = db.begin().await?;
    if let Some(marker) = outbound_migration(&tx).await? {
        anyhow::ensure!(
            marker.version == 1
                && marker.journal_digest == journal_digest
                && marker.config_digest == config_digest,
            "a different route migration was already applied"
        );
        return Ok(());
    }
    outbound_migration::ActiveModel {
        id: Set(1),
        version: Set(1),
        journal_digest: Set(journal_digest.into()),
        config_digest: Set(config_digest.into()),
        completed: Set(false),
        snapshot_routes: Set(serde_json::to_string(&changes.snapshots)?),
    }
    .insert(&tx)
    .await?;
    for proxy in &changes.proxies {
        firemage_wire::ensure_asset_id(&proxy.id)?;
        firemage_wire::ensure_asset_id(&proxy.owner)?;
        proxy.input.validate()?;
        crate::user(&tx, &proxy.owner).await?;
        anyhow::ensure!(
            upstream_proxies::Entity::find_by_id(&proxy.id)
                .one(&tx)
                .await?
                .is_none(),
            "migration proxy ID already exists"
        );
        upstream_proxies::ActiveModel {
            id: Set(proxy.id.clone()),
            owner_id: Set(proxy.owner.clone()),
            alias: Set(proxy.input.alias.clone()),
            revision: Set(1),
            spec: Set(serde_json::to_string(&proxy.input.proxy)?),
            ca_secret: Set(proxy.input.ca_secret.clone()),
        }
        .insert(&tx)
        .await?;
    }
    let owners = changes
        .proxies
        .iter()
        .map(|row| row.owner.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    for owner in owners {
        crate::ensure_secret_graph_replacements(&tx, owner, &[]).await?;
    }
    for snapshot in &changes.snapshots {
        let row = crate::snapshot(&tx, &snapshot.owner, &snapshot.id).await?;
        anyhow::ensure!(
            row.sha256 == snapshot.sha256 && row.manifest == snapshot.manifest,
            "snapshot changed after outbound migration planning"
        );
        super::validation::policy(&tx, &snapshot.owner, &snapshot.policy).await?;
    }
    for row in &changes.rows {
        super::rows::apply_row(&tx, row).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn complete_route_migration(
    db: &DatabaseConnection,
    journal_digest: &str,
    config_digest: &str,
) -> anyhow::Result<()> {
    ensure_digest(journal_digest)?;
    ensure_digest(config_digest)?;
    let result = outbound_migration::Entity::update_many()
        .col_expr(outbound_migration::Column::Completed, Expr::value(true))
        .filter(outbound_migration::Column::Id.eq(1))
        .filter(outbound_migration::Column::Version.eq(1))
        .filter(outbound_migration::Column::JournalDigest.eq(journal_digest))
        .filter(outbound_migration::Column::ConfigDigest.eq(config_digest))
        .exec(db)
        .await?;
    anyhow::ensure!(result.rows_affected == 1, "route migration marker changed");
    Ok(())
}
fn ensure_digest(value: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "invalid migration digest"
    );
    Ok(())
}

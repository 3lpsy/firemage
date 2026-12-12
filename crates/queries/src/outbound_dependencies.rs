use firemage_orm::{secrets, upstream_proxies, users};
use sea_orm::{DatabaseConnection, DatabaseTransaction, TransactionTrait, prelude::*};

pub struct OutboundDependencies {
    pub proxy: upstream_proxies::Model,
    pub secrets: Vec<secrets::Model>,
}

/// Holds SQLite's writer reservation while a caller atomically saves matching configuration.
/// Drop rolls back the no-op update. Callers must not perform network I/O while holding it.
pub struct OutboundDependencyFence {
    _transaction: DatabaseTransaction,
}

pub async fn fence_outbound_dependencies(
    db: &DatabaseConnection,
    dependencies: &[OutboundDependencies],
) -> anyhow::Result<OutboundDependencyFence> {
    anyhow::ensure!(
        !dependencies.is_empty(),
        "outbound dependency fence requires a proxy"
    );
    for dependency in dependencies {
        firemage_wire::ensure_asset_id(&dependency.proxy.id)?;
        firemage_wire::ensure_asset_id(&dependency.proxy.owner_id)?;
        for secret in &dependency.secrets {
            anyhow::ensure!(
                secret.owner_id == dependency.proxy.owner_id,
                "outbound dependency owner mismatch"
            );
            firemage_wire::ensure_name(&secret.name)?;
        }
    }
    let tx = db.begin().await?;
    // Reserve the database writer before reading dependencies, including against other processes.
    let expected = &dependencies[0].proxy;
    upstream_proxies::Entity::update_many()
        .col_expr(
            upstream_proxies::Column::Revision,
            Expr::col(upstream_proxies::Column::Revision),
        )
        .filter(upstream_proxies::Column::Id.eq(&expected.id))
        .exec(&tx)
        .await?;
    for expected in dependencies {
        let owner = users::Entity::find_by_id(&expected.proxy.owner_id)
            .one(&tx)
            .await?
            .ok_or(crate::NotFound("OIDC credential owner"))?;
        firemage_errors::ensure_state!(!owner.disabled, "OIDC credential owner is disabled");
        let proxy = upstream_proxies::Entity::find_by_id(&expected.proxy.id)
            .one(&tx)
            .await?
            .ok_or(crate::NotFound("OIDC proxy"))?;
        firemage_errors::ensure_state!(
            proxy == expected.proxy,
            "OIDC proxy changed during validation; retry"
        );
        for expected in &expected.secrets {
            let secret =
                secrets::Entity::find_by_id((expected.owner_id.clone(), expected.name.clone()))
                    .one(&tx)
                    .await?
                    .ok_or(crate::NotFound("OIDC credential"))?;
            firemage_errors::ensure_state!(
                secret == *expected,
                "OIDC credential changed during validation; retry"
            );
        }
    }
    Ok(OutboundDependencyFence { _transaction: tx })
}

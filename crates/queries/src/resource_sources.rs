use firemage_orm::resource_sources;
use firemage_wire::{OutboundRoute, RemoteResourceSource, ResourceSourceKind};
use sea_orm::{ConnectionTrait, Set, TransactionTrait, prelude::*};

/// Source metadata is private to import authorization; published kernel-byte access is separate.
pub async fn resource_source(
    db: &impl ConnectionTrait,
    kind: ResourceSourceKind,
    id: &str,
) -> anyhow::Result<Option<resource_sources::Model>> {
    kind.ensure_id(id)?;
    Ok(
        resource_sources::Entity::find_by_id((kind.as_str().to_owned(), id.to_owned()))
            .one(db)
            .await?,
    )
}

/// Replaces provenance against its captured revision in the caller's catalog transaction.
pub async fn set_resource_source(
    db: &impl ConnectionTrait,
    kind: ResourceSourceKind,
    id: &str,
    owner: &str,
    expected: Option<&resource_sources::Model>,
    source: Option<&RemoteResourceSource>,
) -> anyhow::Result<()> {
    kind.ensure_id(id)?;
    firemage_wire::ensure_asset_id(owner)?;
    let current = resource_source(db, kind, id).await?;
    anyhow::ensure!(
        current.as_ref() == expected,
        "catalog source changed during import"
    );
    if let Some(source) = source {
        source.validate()?;
        if matches!(kind, ResourceSourceKind::Kernel) {
            anyhow::ensure!(
                source.git.is_none() && source.auth == Default::default(),
                "kernel sources do not support Git or asset authentication"
            );
        }
        for name in source.auth.secret_names() {
            crate::secret(db, owner, &name).await?;
        }
        if let OutboundRoute::Proxy { proxy } = &source.connection.route {
            crate::upstream_proxy(db, owner, proxy).await?;
        }
        let revision = current
            .as_ref()
            .map_or(Some(1), |row| row.revision.checked_add(1))
            .ok_or_else(|| anyhow::anyhow!("catalog source revision overflow"))?;
        let row = resource_sources::ActiveModel {
            resource_kind: Set(kind.as_str().into()),
            resource_id: Set(id.into()),
            owner_id: Set(owner.into()),
            revision: Set(revision),
            source: Set(serde_json::to_string(source)?),
            incarnation: Set(current.as_ref().map_or_else(
                || uuid::Uuid::new_v4().to_string(),
                |row| row.incarnation.clone(),
            )),
        };
        if current.is_some() {
            row.update(db).await?;
        } else {
            row.insert(db).await?;
        }
    } else if current.is_some() {
        resource_sources::Entity::delete_by_id((kind.as_str().to_owned(), id.to_owned()))
            .exec(db)
            .await?;
    }
    Ok(())
}

pub async fn owner_catalog_sources(
    db: &impl ConnectionTrait,
    owner: &str,
) -> anyhow::Result<Vec<resource_sources::Model>> {
    firemage_wire::ensure_asset_id(owner)?;
    Ok(resource_sources::Entity::find()
        .filter(resource_sources::Column::OwnerId.eq(owner))
        .all(db)
        .await?)
}

pub async fn proxy_catalog_sources(
    db: &impl ConnectionTrait,
    owner: &str,
    proxy: &str,
) -> anyhow::Result<Vec<resource_sources::Model>> {
    crate::upstream_proxy(db, owner, proxy).await?;
    let rows = resource_sources::Entity::find()
        .filter(resource_sources::Column::OwnerId.eq(owner))
        .all(db)
        .await?;
    let mut references = Vec::new();
    for row in rows {
        let source: RemoteResourceSource = serde_json::from_str(&row.source)?;
        if matches!(&source.connection.route, OutboundRoute::Proxy { proxy: id } if id == proxy) {
            references.push(row);
        }
    }
    Ok(references)
}

pub async fn replace_resource_source(
    db: &DatabaseConnection,
    kind: ResourceSourceKind,
    id: &str,
    owner: &str,
    expected: Option<&resource_sources::Model>,
    source: Option<&RemoteResourceSource>,
    authorization: Option<&crate::ResourceAuthorization>,
) -> anyhow::Result<()> {
    let tx = db.begin().await?;
    crate::reserve_secret_graph(&tx, owner).await?;
    if let Some(authorization) = authorization {
        authorization.ensure_current(&tx).await?;
    }
    set_resource_source(&tx, kind, id, owner, expected, source).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
#[path = "tests/resource_source_tests.rs"]
mod tests;

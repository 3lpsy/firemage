use firemage_orm::kernel_aliases;
use sea_orm::{ConnectionTrait, Set, TransactionTrait, prelude::*, sea_query::OnConflict};

pub async fn kernel_aliases(db: &DatabaseConnection) -> anyhow::Result<Vec<kernel_aliases::Model>> {
    Ok(kernel_aliases::Entity::find().all(db).await?)
}
pub async fn set_kernel_alias(
    db: &impl ConnectionTrait,
    name: &str,
    alias: Option<&str>,
) -> anyhow::Result<()> {
    firemage_wire::ensure_kernel_name(name)?;
    if let Some(alias) = alias {
        firemage_wire::KernelAlias {
            alias: Some(alias.to_owned()),
        }
        .validate()?;
        kernel_aliases::Entity::insert(kernel_aliases::ActiveModel {
            name: Set(name.into()),
            alias: Set(alias.into()),
        })
        .on_conflict(
            OnConflict::column(kernel_aliases::Column::Name)
                .update_column(kernel_aliases::Column::Alias)
                .to_owned(),
        )
        .exec_without_returning(db)
        .await?;
    } else {
        kernel_aliases::Entity::delete_by_id(name).exec(db).await?;
    }
    Ok(())
}

/// Registers source provenance and its alias as one catalog change.
pub async fn register_kernel_source(
    db: &DatabaseConnection,
    owner: &str,
    name: &str,
    alias: &str,
    expected: Option<&firemage_orm::resource_sources::Model>,
    source: Option<&firemage_wire::RemoteResourceSource>,
    authorization: Option<&crate::ResourceAuthorization>,
) -> anyhow::Result<()> {
    let tx = db.begin().await?;
    crate::reserve_secret_graph(&tx, owner).await?;
    if let Some(authorization) = authorization {
        authorization.ensure_current(&tx).await?;
    }
    crate::set_resource_source(
        &tx,
        firemage_wire::ResourceSourceKind::Kernel,
        name,
        owner,
        expected,
        source,
    )
    .await?;
    set_kernel_alias(&tx, name, Some(alias)).await?;
    tx.commit().await?;
    Ok(())
}

use firemage_orm::credential_providers as providers;
use firemage_wire::{CredentialProviderInput, CredentialProviderUpdate};
use sea_orm::{ConnectionTrait, Set, TransactionTrait, prelude::*};

pub async fn credential_provider(
    db: &impl ConnectionTrait,
    owner: &str,
    id: &str,
) -> anyhow::Result<providers::Model> {
    firemage_wire::ensure_asset_id(owner)?;
    firemage_wire::ensure_asset_id(id)?;
    providers::Entity::find_by_id(id)
        .filter(providers::Column::OwnerId.eq(owner))
        .one(db)
        .await?
        .ok_or_else(|| crate::NotFound("credential provider").into())
}
pub async fn credential_providers(
    db: &impl ConnectionTrait,
    owner: &str,
) -> anyhow::Result<Vec<providers::Model>> {
    firemage_wire::ensure_asset_id(owner)?;
    Ok(providers::Entity::find()
        .filter(providers::Column::OwnerId.eq(owner))
        .all(db)
        .await?)
}
async fn validate(
    db: &impl ConnectionTrait,
    owner: &str,
    input: &CredentialProviderInput,
) -> anyhow::Result<()> {
    input.validate()?;
    for name in input.source.secret_names() {
        firemage_errors::ensure_valid!(
            firemage_orm::secrets::Entity::find_by_id((owner.to_owned(), name.to_owned()))
                .one(db)
                .await?
                .is_some(),
            "credential secret not found"
        );
    }
    Ok(())
}
pub async fn insert_credential_provider(
    db: &DatabaseConnection,
    owner: &str,
    input: &CredentialProviderInput,
) -> anyhow::Result<providers::Model> {
    firemage_wire::ensure_asset_id(owner)?;
    let tx = db.begin().await?;
    crate::reserve_secret_graph(&tx, owner).await?;
    validate(&tx, owner, input).await?;
    let id = uuid::Uuid::new_v4().to_string();
    crate::ensure_secret_graph(
        &tx,
        owner,
        crate::GraphReplacement::Provider(&id, &input.source),
    )
    .await?;
    let row = providers::ActiveModel {
        id: Set(id),
        owner_id: Set(owner.into()),
        name: Set(input.name.clone()),
        revision: Set(1),
        spec: Set(serde_json::to_string(&input.source)?),
    }
    .insert(&tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}
pub async fn update_credential_provider(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
    input: &CredentialProviderUpdate,
) -> anyhow::Result<providers::Model> {
    let tx = db.begin().await?;
    crate::reserve_secret_graph(&tx, owner).await?;
    credential_provider(&tx, owner, id).await?;
    validate(&tx, owner, &input.input).await?;
    if !input.input.source.is_aws_provider() {
        firemage_errors::ensure_state!(
            !crate::is_credential_provider_egress_used(&tx, owner, id).await?,
            "credential provider is used for egress signing and must produce AWS credentials"
        );
        for mount in crate::mounts_owned(&tx, owner).await? {
            let definition: firemage_wire::MountDefinition = serde_json::from_str(&mount.spec)?;
            if matches!(definition.source, firemage_wire::MountSource::S3 { credential_provider, .. } if credential_provider == id)
            {
                return Err(firemage_errors::conflict!(
                    "credential provider is used by an S3 mount and must produce AWS credentials"
                ));
            }
        }
    }
    crate::ensure_secret_graph(
        &tx,
        owner,
        crate::GraphReplacement::Provider(id, &input.input.source),
    )
    .await?;
    let revision = i64::try_from(input.revision)?;
    firemage_errors::ensure_valid!(
        revision > 0 && revision < i64::MAX,
        "invalid credential provider revision"
    );
    let result = providers::Entity::update_many()
        .col_expr(
            providers::Column::Name,
            Expr::value(input.input.name.clone()),
        )
        .col_expr(
            providers::Column::Spec,
            Expr::value(serde_json::to_string(&input.input.source)?),
        )
        .col_expr(providers::Column::Revision, Expr::value(revision + 1))
        .filter(providers::Column::Id.eq(id))
        .filter(providers::Column::OwnerId.eq(owner))
        .filter(providers::Column::Revision.eq(revision))
        .exec(&tx)
        .await?;
    if result.rows_affected != 1 {
        return Err(crate::CatalogRevisionConflict.into());
    }
    let row = credential_provider(&tx, owner, id).await?;
    tx.commit().await?;
    Ok(row)
}
pub async fn delete_credential_provider(
    db: &DatabaseConnection,
    owner: &str,
    id: &str,
) -> anyhow::Result<()> {
    let tx = db.begin().await?;
    crate::reserve_secret_graph(&tx, owner).await?;
    credential_provider(&tx, owner, id).await?;
    if crate::is_credential_provider_egress_used(&tx, owner, id).await? {
        return Err(crate::CatalogInUse.into());
    }
    for row in crate::secrets(&tx, owner).await? {
        let source: firemage_wire::SecretSource = row
            .source
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        if matches!(source, firemage_wire::SecretSource::VaultKv(source) if source.provider == id) {
            return Err(crate::CatalogInUse.into());
        }
    }
    for mount in crate::mounts_owned(&tx, owner).await? {
        let definition: firemage_wire::MountDefinition = serde_json::from_str(&mount.spec)?;
        if let firemage_wire::MountSource::S3 {
            credential_provider,
            ..
        } = definition.source
            && credential_provider == id
        {
            return Err(crate::CatalogInUse.into());
        }
    }
    providers::Entity::delete_by_id(id).exec(&tx).await?;
    tx.commit().await?;
    Ok(())
}

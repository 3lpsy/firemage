use firemage_orm::secrets;
use firemage_wire::{SecretSource, SecretSourceUpdate};
use sea_orm::{Set, TransactionTrait, prelude::*};

/// Replaces the stored payload and source in one owner-fenced, revision-checked mutation.
pub async fn put_secret_source(
    db: &DatabaseConnection,
    owner: &str,
    name: &str,
    input: &SecretSourceUpdate,
) -> anyhow::Result<secrets::Model> {
    firemage_wire::ensure_name(name)?;
    input
        .source
        .ensure_valid()
        .map_err(|error| firemage_errors::invalid!("{error}"))?;
    firemage_wire::ensure_asset_id(&input.source.provider)?;
    let tx = db.begin().await?;
    crate::reserve_secret_graph(&tx, owner).await?;
    let previous = secrets::Entity::find_by_id((owner.to_owned(), name.to_owned()))
        .one(&tx)
        .await?;
    match (&previous, input.revision) {
        (None, None) => firemage_wire::ensure_alias("secret name", name)?,
        (Some(row), Some(revision)) if u64::try_from(row.revision)? == revision => {}
        _ => return Err(crate::CatalogRevisionConflict.into()),
    }
    let provider = crate::credential_provider(&tx, owner, &input.source.provider).await?;
    let provider: firemage_wire::ProviderSource = serde_json::from_str(&provider.spec)?;
    firemage_errors::ensure_valid!(
        matches!(provider, firemage_wire::ProviderSource::VaultKv(_)),
        "selected provider does not resolve Vault Secret values"
    );
    let source = SecretSource::VaultKv(input.source.clone());
    crate::ensure_secret_graph(&tx, owner, crate::GraphReplacement::Secret(name, &source)).await?;
    let revision = previous.as_ref().map_or(Ok(1), |row| {
        row.revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("secret revision exhausted"))
    })?;
    let row = secrets::ActiveModel {
        owner_id: Set(owner.into()),
        name: Set(name.into()),
        ciphertext: Set(String::new()),
        updated_at: Set(crate::now()),
        source: Set(Some(serde_json::to_string(&source)?)),
        revision: Set(revision),
        incarnation: Set(previous
            .as_ref()
            .map(|row| row.incarnation.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())),
    };
    if previous.is_some() {
        row.update(&tx).await?;
    } else {
        row.insert(&tx).await?;
    }
    let row = crate::secret(&tx, owner, name).await?;
    tx.commit().await?;
    Ok(row)
}

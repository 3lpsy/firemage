use firemage_orm::credentials;
use sea_orm::{TransactionTrait, prelude::*};

/// Replaces API token `current` with `hash`: same user, name and scope, living as long as
/// `current` did, at most `maximum` seconds. `current` is deleted in the same transaction, so
/// of two concurrent rotations of one token only the first succeeds.
pub async fn rotate_api_credential(
    db: &DatabaseConnection,
    current: &credentials::Model,
    hash: String,
    maximum: i64,
) -> anyhow::Result<credentials::Model> {
    firemage_errors::ensure_permitted!(
        current.kind == "api",
        "only an API token can rotate itself; a session refreshes instead"
    );
    let created_at = current.created_at.ok_or_else(|| {
        firemage_errors::invalid!("this token predates rotation; mint a new one to rotate it")
    })?;
    let lifetime = current.expires_at.saturating_sub(created_at);
    firemage_errors::ensure_valid!(lifetime > 0, "this token has no lifetime to rotate to");
    let transaction = db.begin().await?;
    let now = crate::now();
    let removed = credentials::Entity::delete_many()
        .filter(credentials::Column::Id.eq(&current.id))
        .filter(credentials::Column::TokenHash.eq(&current.token_hash))
        .filter(credentials::Column::Kind.eq("api"))
        .filter(credentials::Column::ExpiresAt.gt(now))
        .exec(&transaction)
        .await?;
    firemage_errors::ensure_authenticated!(
        removed.rows_affected == 1,
        "token expired, revoked or already rotated"
    );
    let credential = super::insert(
        &transaction,
        &current.user_id,
        hash,
        "api",
        &current.name,
        now.saturating_add(lifetime.min(maximum)),
        None,
        &current.scope,
    )
    .await?;
    transaction.commit().await?;
    Ok(credential)
}

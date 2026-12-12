use firemage_orm::{credentials, users};
use sea_orm::{ConnectionTrait, Set, TransactionTrait, prelude::*};

mod proof;
mod rotation;
pub use proof::CredentialRevoked;
pub(crate) use proof::is_authority_changed;
pub use rotation::rotate_api_credential;

/// Renewal writes at most once a minute per session, not on every request.
const RENEWAL_STEP: i64 = 60;

pub async fn insert_credential(
    db: &impl ConnectionTrait,
    user_id: &str,
    hash: String,
    kind: &str,
    name: &str,
    expires_at: i64,
) -> anyhow::Result<credentials::Model> {
    insert(db, user_id, hash, kind, name, expires_at, None, "full").await
}
/// A login session for `proof`, the user row the login verified; it fails with
/// `CredentialRevoked` once a reset, disable or unlink changed that user. One with
/// `renewable_until` slides with activity up to that deadline.
pub async fn insert_session(
    db: &DatabaseConnection,
    proof: &users::Model,
    hash: String,
    expires_at: i64,
    renewable_until: Option<i64>,
) -> anyhow::Result<credentials::Model> {
    anyhow::ensure!(
        renewable_until.is_none_or(|deadline| expires_at <= deadline),
        "a session cannot expire after its renewal deadline"
    );
    let transaction = db.begin().await?;
    proof::ensure_user_current(&transaction, proof).await?;
    let credential = insert(
        &transaction,
        &proof.id,
        hash,
        "session",
        "login",
        expires_at,
        renewable_until,
        "full",
    )
    .await?;
    transaction.commit().await?;
    Ok(credential)
}
#[allow(clippy::too_many_arguments)]
async fn insert(
    db: &impl ConnectionTrait,
    user_id: &str,
    hash: String,
    kind: &str,
    name: &str,
    expires_at: i64,
    renewable_until: Option<i64>,
    scope: &str,
) -> anyhow::Result<credentials::Model> {
    firemage_errors::ensure_valid!(
        expires_at > crate::now(),
        "expiration must be in the future"
    );
    Ok(credentials::ActiveModel {
        id: Set(uuid::Uuid::new_v4().to_string()),
        user_id: Set(user_id.into()),
        token_hash: Set(hash),
        kind: Set(kind.into()),
        name: Set(name.into()),
        expires_at: Set(expires_at),
        renewable_until: Set(renewable_until),
        scope: Set(scope.into()),
        created_at: Set(Some(crate::now())),
    }
    .insert(db)
    .await?)
}
/// Slides a live renewable session to `idle` seconds from now, never past its deadline, and
/// returns the new expiry. The write only moves an unexpired row forward, so a revoked or
/// expired session stays gone and no new credential is minted.
pub async fn renew_session(
    db: &DatabaseConnection,
    credential: &credentials::Model,
    idle: i64,
) -> anyhow::Result<Option<i64>> {
    let Some(deadline) = credential.renewable_until else {
        return Ok(None);
    };
    let now = crate::now();
    let expires_at = deadline.min(now.saturating_add(idle));
    if expires_at < credential.expires_at.saturating_add(RENEWAL_STEP) {
        return Ok(None);
    }
    let update = credentials::Entity::update_many()
        .col_expr(credentials::Column::ExpiresAt, Expr::value(expires_at))
        .filter(credentials::Column::Id.eq(&credential.id))
        .filter(credentials::Column::Kind.eq("session"))
        .filter(credentials::Column::ExpiresAt.gt(now))
        .filter(credentials::Column::ExpiresAt.lt(expires_at))
        .exec(db)
        .await?;
    Ok((update.rows_affected == 1).then_some(expires_at))
}
/// A new API token's name, expiry and scope; the caller has checked the scope against its parent.
pub struct ApiCredential<'a> {
    pub name: &'a str,
    pub expires_at: i64,
    pub scope: &'a str,
}
/// Mints an API token from `parent`, the credential that authenticated the request, failing
/// with `CredentialRevoked` once it is gone. Inserts before counting under the writer
/// transaction, so concurrent issuers share the cap.
pub async fn insert_api_credential(
    db: &DatabaseConnection,
    parent: &credentials::Model,
    hash: String,
    token: ApiCredential<'_>,
    maximum: u64,
) -> anyhow::Result<credentials::Model> {
    let user_id = parent.user_id.as_str();
    let transaction = db.begin().await?;
    proof::ensure_parent_live(&transaction, parent).await?;
    let credential = insert(
        &transaction,
        user_id,
        hash,
        "api",
        token.name,
        token.expires_at,
        None,
        token.scope,
    )
    .await?;
    let live = credentials::Entity::find()
        .filter(credentials::Column::UserId.eq(user_id))
        .filter(credentials::Column::Kind.eq("api"))
        .filter(credentials::Column::ExpiresAt.gt(crate::now()))
        .count(&transaction)
        .await?;
    firemage_errors::ensure_valid!(
        live <= maximum,
        "a user may hold at most {maximum} live API tokens"
    );
    transaction.commit().await?;
    Ok(credential)
}

pub async fn authenticate(
    db: &DatabaseConnection,
    hash: &str,
) -> anyhow::Result<Option<(users::Model, credentials::Model)>> {
    let credential = credentials::Entity::find()
        .filter(credentials::Column::TokenHash.eq(hash))
        .filter(credentials::Column::ExpiresAt.gt(crate::now()))
        .one(db)
        .await?;
    let Some(credential) = credential else {
        return Ok(None);
    };
    Ok(users::Entity::find_by_id(&credential.user_id)
        .filter(users::Column::Disabled.eq(false))
        .one(db)
        .await?
        .map(|user| (user, credential)))
}
/// Rechecks a live connection's credential by id, so a session refresh (new hash) keeps it.
pub async fn authenticate_id(
    db: &DatabaseConnection,
    id: &str,
) -> anyhow::Result<Option<(users::Model, credentials::Model)>> {
    let credential = credentials::Entity::find_by_id(id)
        .filter(credentials::Column::ExpiresAt.gt(crate::now()))
        .one(db)
        .await?;
    let Some(credential) = credential else {
        return Ok(None);
    };
    Ok(users::Entity::find_by_id(&credential.user_id)
        .filter(users::Column::Disabled.eq(false))
        .one(db)
        .await?
        .map(|user| (user, credential)))
}
pub async fn rotate(
    db: &DatabaseConnection,
    old_hash: &str,
    new_hash: String,
    expires_at: i64,
) -> anyhow::Result<()> {
    let transaction = db.begin().await?;
    let update = credentials::Entity::update_many()
        .col_expr(credentials::Column::TokenHash, Expr::value(new_hash))
        .col_expr(credentials::Column::ExpiresAt, Expr::value(expires_at))
        .filter(credentials::Column::TokenHash.eq(old_hash))
        .filter(credentials::Column::Kind.eq("session"))
        .filter(credentials::Column::ExpiresAt.gt(crate::now()))
        .exec(&transaction)
        .await?;
    firemage_errors::ensure_authenticated!(
        update.rows_affected == 1,
        "session expired or already refreshed"
    );
    transaction.commit().await?;
    Ok(())
}
/// The owner's API tokens that can still authenticate.
pub async fn api_tokens(
    db: &DatabaseConnection,
    owner: &str,
) -> anyhow::Result<Vec<credentials::Model>> {
    Ok(credentials::Entity::find()
        .filter(credentials::Column::UserId.eq(owner))
        .filter(credentials::Column::Kind.eq("api"))
        .filter(credentials::Column::ExpiresAt.gt(crate::now()))
        .all(db)
        .await?)
}
/// Deletes sessions and API tokens past their expiry, which can never authenticate again.
pub async fn delete_expired_credentials(db: &DatabaseConnection) -> anyhow::Result<u64> {
    Ok(credentials::Entity::delete_many()
        .filter(credentials::Column::ExpiresAt.lte(crate::now()))
        .exec(db)
        .await?
        .rows_affected)
}
pub async fn delete_token(db: &DatabaseConnection, owner: &str, id: &str) -> anyhow::Result<bool> {
    Ok(credentials::Entity::delete_many()
        .filter(credentials::Column::Id.eq(id))
        .filter(credentials::Column::UserId.eq(owner))
        .exec(db)
        .await?
        .rows_affected
        == 1)
}

#[cfg(test)]
mod tests;

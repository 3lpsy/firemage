use firemage_orm::{credentials, users};
use sea_orm::{ConnectionTrait, prelude::*};

/// An issuer's authentication proof was revoked before its credential could be written.
#[derive(Debug)]
pub struct CredentialRevoked;
impl std::fmt::Display for CredentialRevoked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("authentication was revoked; sign in again")
    }
}
impl std::error::Error for CredentialRevoked {}

/// True when a change to these fields must revoke the user's credentials and the proofs
/// issued from them.
pub(crate) fn is_authority_changed(old: &users::Model, new: &users::Model) -> bool {
    old.password_hash != new.password_hash
        || old.admin != new.admin
        || old.disabled != new.disabled
        || old.oidc_subject != new.oidc_subject
        || old.oidc_issuer != new.oidc_issuer
}

/// Fails unless `proof`, the user row a login verified, is still the user's current, enabled
/// authority. Runs on the single writer, so no revocation can commit between it and the insert.
pub(super) async fn ensure_user_current(
    db: &impl ConnectionTrait,
    proof: &users::Model,
) -> anyhow::Result<()> {
    let current = users::Entity::find_by_id(&proof.id).one(db).await?;
    match current {
        Some(current) if !current.disabled && !is_authority_changed(proof, &current) => Ok(()),
        _ => Err(CredentialRevoked.into()),
    }
}

/// Fails unless the credential that authenticated a token request still exists and is live.
pub(super) async fn ensure_parent_live(
    db: &impl ConnectionTrait,
    parent: &credentials::Model,
) -> anyhow::Result<()> {
    let live = credentials::Entity::find_by_id(&parent.id)
        .filter(credentials::Column::UserId.eq(&parent.user_id))
        .filter(credentials::Column::ExpiresAt.gt(crate::now()))
        .one(db)
        .await?;
    match live {
        Some(_) => Ok(()),
        None => Err(CredentialRevoked.into()),
    }
}

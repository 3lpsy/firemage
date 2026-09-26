use firemage_orm::users;
use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait, Set};

/// Fixed owner of every resource in a `firemage direct` data directory.
pub const DIRECT_OWNER_ID: &str = "00000000-0000-4000-8000-000000000000";
pub const DIRECT_OWNER_NAME: &str = "direct";

/// Returns the direct owner row, creating it on first use. The row is disabled, non-admin and
/// has no password or OIDC binding, so it stays inert if `serve` later opens the directory.
pub async fn ensure_direct_owner(db: &DatabaseConnection) -> anyhow::Result<users::Model> {
    if let Some(row) = users::Entity::find_by_id(DIRECT_OWNER_ID).one(db).await? {
        return Ok(row);
    }
    anyhow::ensure!(
        crate::user_by_name(db, DIRECT_OWNER_NAME).await?.is_none(),
        "data directory belongs to a server with a user named {DIRECT_OWNER_NAME}"
    );
    Ok(users::ActiveModel {
        id: Set(DIRECT_OWNER_ID.into()),
        username: Set(DIRECT_OWNER_NAME.into()),
        password_hash: Set(None),
        admin: Set(false),
        disabled: Set(true),
        oidc_subject: Set(None),
        oidc_issuer: Set(None),
    }
    .insert(db)
    .await?)
}

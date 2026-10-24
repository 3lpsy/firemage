use firemage_orm::oidc_replay;
use sea_orm::{Set, TransactionTrait, prelude::*};

// Consume only after token validation; the first write serializes cleanup, replay and capacity checks.
pub async fn consume_oidc_token(
    db: &DatabaseConnection,
    token_hash: &str,
    expires_at: i64,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        token_hash.len() == 64 && token_hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid OIDC token hash"
    );
    let now = crate::now();
    anyhow::ensure!(
        expires_at > now && expires_at <= now + 361,
        "OIDC identity token must be freshly issued"
    );
    let tx = db.begin().await?;
    oidc_replay::Entity::delete_many()
        .filter(oidc_replay::Column::ExpiresAt.lte(now))
        .exec(&tx)
        .await?;
    anyhow::ensure!(
        oidc_replay::Entity::find_by_id(token_hash)
            .one(&tx)
            .await?
            .is_none(),
        "OIDC identity token was already used"
    );
    anyhow::ensure!(
        oidc_replay::Entity::find().count(&tx).await? < 4096,
        "too many recent OIDC logins; retry in a few minutes"
    );
    oidc_replay::ActiveModel {
        token_hash: Set(token_hash.into()),
        expires_at: Set(expires_at),
    }
    .insert(&tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
#[path = "tests/oidc_replay_tests.rs"]
mod tests;

use crate::{connect, consume_oidc_token, now};
use firemage_orm::oidc_replay;
use sea_orm::{ActiveModelTrait, EntityTrait, Set};

#[tokio::test]
async fn oidc_consumption_is_atomic_and_cleans_expired_proofs() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("replay.db").display()
    );
    let db = connect(&url).await.unwrap();
    let other = connect(&url).await.unwrap();
    let hash = "a".repeat(64);
    let expires = now() + 300;
    let (first, second) = tokio::join!(
        consume_oidc_token(&other, &hash, expires),
        consume_oidc_token(&db, &hash, expires),
    );
    assert_ne!(first.is_ok(), second.is_ok());
    oidc_replay::ActiveModel {
        token_hash: Set("b".repeat(64)),
        expires_at: Set(now() - 1),
    }
    .insert(&db)
    .await
    .unwrap();
    consume_oidc_token(&db, &"c".repeat(64), expires)
        .await
        .unwrap();
    assert!(
        oidc_replay::Entity::find_by_id("b".repeat(64))
            .one(&db)
            .await
            .unwrap()
            .is_none()
    );
    assert!(consume_oidc_token(&db, &hash, expires).await.is_err());
}

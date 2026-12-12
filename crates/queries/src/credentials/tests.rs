use crate::{
    ApiCredential, CredentialRevoked, add_user, api_tokens, authenticate, connect,
    delete_expired_credentials, delete_token, insert_api_credential, insert_credential,
    insert_session, now, renew_session, rotate_api_credential, update_user,
};
use firemage_orm::credentials;
use sea_orm::{ActiveModelTrait, EntityTrait, PaginatorTrait, Set};

// Expired sessions and tokens never authenticate again: the token list leaves them out and
// the purge deletes them, keeping live credentials.
#[tokio::test]
async fn expired_credentials_are_unlisted_and_purged() {
    let db = connect("sqlite::memory:").await.unwrap();
    let user = add_user(&db, "alice".into(), None, false, None)
        .await
        .unwrap();
    insert_credential(&db, &user.id, "a".repeat(64), "api", "live", now() + 600)
        .await
        .unwrap();
    for (hash, kind) in [("b", "api"), ("c", "session")] {
        credentials::ActiveModel {
            id: Set(format!("expired-{kind}")),
            user_id: Set(user.id.clone()),
            token_hash: Set(hash.repeat(64)),
            kind: Set(kind.into()),
            name: Set("expired".into()),
            expires_at: Set(now() - 1),
            renewable_until: Set(None),
            scope: Set("full".into()),
            created_at: Set(None),
        }
        .insert(&db)
        .await
        .unwrap();
    }
    let listed = api_tokens(&db, &user.id).await.unwrap();
    let names: Vec<_> = listed.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["live"]);
    assert_eq!(delete_expired_credentials(&db).await.unwrap(), 2);
    assert_eq!(credentials::Entity::find().count(&db).await.unwrap(), 1);
}

async fn stored(db: &sea_orm::DatabaseConnection, id: &str) -> Option<credentials::Model> {
    credentials::Entity::find_by_id(id).one(db).await.unwrap()
}

// Activity slides a renewable session forward, never past its deadline; a fixed one never moves.
#[tokio::test]
async fn an_active_session_renews_up_to_its_deadline() {
    let db = connect("sqlite::memory:").await.unwrap();
    let user = add_user(&db, "alice".into(), None, false, None)
        .await
        .unwrap();
    let deadline = now() + 7200;
    let live = insert_session(&db, &user, "a".repeat(64), now() + 600, Some(deadline))
        .await
        .unwrap();
    let before = now();
    let renewed = renew_session(&db, &live, 3600).await.unwrap().unwrap();
    assert!((before + 3600..=now() + 3600).contains(&renewed));
    let row = stored(&db, &live.id).await.unwrap();
    assert_eq!(row.expires_at, renewed);
    assert_eq!(
        row.token_hash, live.token_hash,
        "renewal mints no credential"
    );
    assert_eq!(
        renew_session(&db, &row, 86_400).await.unwrap(),
        Some(deadline)
    );
    let row = stored(&db, &live.id).await.unwrap();
    assert_eq!(renew_session(&db, &row, 86_400).await.unwrap(), None);
    assert_eq!(stored(&db, &live.id).await.unwrap().expires_at, deadline);
    let fixed = insert_session(&db, &user, "b".repeat(64), now() + 600, None)
        .await
        .unwrap();
    assert_eq!(renew_session(&db, &fixed, 3600).await.unwrap(), None);
    assert!(
        insert_session(&db, &user, "c".repeat(64), deadline + 1, Some(deadline))
            .await
            .is_err()
    );
}

// An idle session expires, and neither it nor a revoked one renews or comes back.
#[tokio::test]
async fn an_idle_or_revoked_session_does_not_renew() {
    let db = connect("sqlite::memory:").await.unwrap();
    let user = add_user(&db, "alice".into(), None, false, None)
        .await
        .unwrap();
    let idle = insert_session(&db, &user, "a".repeat(64), now() + 600, Some(now() + 7200))
        .await
        .unwrap();
    let mut lapsed: credentials::ActiveModel = idle.clone().into();
    let past = now() - 1;
    lapsed.expires_at = Set(past);
    lapsed.update(&db).await.unwrap();
    assert!(authenticate(&db, &idle.token_hash).await.unwrap().is_none());
    assert_eq!(renew_session(&db, &idle, 3600).await.unwrap(), None);
    assert_eq!(stored(&db, &idle.id).await.unwrap().expires_at, past);
    let revoked = insert_session(&db, &user, "b".repeat(64), now() + 600, Some(now() + 7200))
        .await
        .unwrap();
    assert!(delete_token(&db, &user.id, &revoked.id).await.unwrap());
    assert_eq!(renew_session(&db, &revoked, 3600).await.unwrap(), None);
    assert!(stored(&db, &revoked.id).await.is_none());
}

// Login and OIDC verify a user row, then issue: a reset committed between the two refuses it.
#[tokio::test]
async fn a_session_is_refused_after_its_login_proof_is_revoked() {
    let db = connect("sqlite::memory:").await.unwrap();
    let proof = add_user(&db, "alice".into(), Some("old".into()), false, None)
        .await
        .unwrap();
    let mut reset = proof.clone();
    reset.password_hash = Some("new".into());
    update_user(&db, reset.clone()).await.unwrap();
    let refused = insert_session(&db, &proof, "a".repeat(64), now() + 600, None).await;
    assert!(refused.unwrap_err().is::<CredentialRevoked>());
    insert_session(&db, &reset, "b".repeat(64), now() + 600, None)
        .await
        .unwrap();
}

// A token request whose authenticating credential was revoked mints nothing.
#[tokio::test]
async fn an_api_token_is_refused_after_its_parent_is_revoked() {
    let db = connect("sqlite::memory:").await.unwrap();
    let user = add_user(&db, "alice".into(), None, false, None)
        .await
        .unwrap();
    let parent = insert_credential(&db, &user.id, "a".repeat(64), "api", "parent", now() + 600)
        .await
        .unwrap();
    assert!(delete_token(&db, &user.id, &parent.id).await.unwrap());
    let child = ApiCredential {
        name: "child",
        expires_at: now() + 60,
        scope: "full",
    };
    let refused = insert_api_credential(&db, &parent, "b".repeat(64), child, 8).await;
    assert!(refused.unwrap_err().is::<CredentialRevoked>());
    assert!(api_tokens(&db, &user.id).await.unwrap().is_empty());
}

// Rotation keeps the token's name, scope and lifetime, revokes the old token at once, and a
// second rotation of the same token fails; a session never rotates this way.
#[tokio::test]
async fn an_api_token_rotates_once_to_its_own_lifetime() {
    let db = connect("sqlite::memory:").await.unwrap();
    let user = add_user(&db, "alice".into(), None, false, None)
        .await
        .unwrap();
    let token = ApiCredential {
        name: "ci",
        expires_at: now() + 3600,
        scope: "provision",
    };
    let parent = insert_credential(&db, &user.id, "p".repeat(64), "api", "parent", now() + 7200)
        .await
        .unwrap();
    let old = insert_api_credential(&db, &parent, "a".repeat(64), token, 8)
        .await
        .unwrap();
    let new = rotate_api_credential(&db, &old, "b".repeat(64), 86_400)
        .await
        .unwrap();
    assert_eq!((new.name.as_str(), new.scope.as_str()), ("ci", "provision"));
    assert!((now() + 3599..=now() + 3600).contains(&new.expires_at));
    assert!(stored(&db, &old.id).await.is_none());
    assert!(authenticate(&db, &old.token_hash).await.unwrap().is_none());
    assert!(
        rotate_api_credential(&db, &old, "c".repeat(64), 86_400)
            .await
            .is_err()
    );
    let capped = rotate_api_credential(&db, &new, "d".repeat(64), 60)
        .await
        .unwrap();
    assert!(capped.expires_at <= now() + 60);
    let session = insert_session(&db, &user, "e".repeat(64), now() + 600, None)
        .await
        .unwrap();
    assert!(
        rotate_api_credential(&db, &session, "f".repeat(64), 86_400)
            .await
            .is_err()
    );
}

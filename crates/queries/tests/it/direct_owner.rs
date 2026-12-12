use firemage_queries::{DIRECT_OWNER_ID, ensure_direct_owner};

#[tokio::test]
async fn direct_owner_is_fixed_inert_and_idempotent() {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let first = ensure_direct_owner(&db).await.unwrap();
    let second = ensure_direct_owner(&db).await.unwrap();
    assert_eq!(first, second);
    assert_eq!(first.id, DIRECT_OWNER_ID);
    firemage_wire::ensure_asset_id(&first.id).unwrap();
    assert!(first.disabled && !first.admin && first.password_hash.is_none());
    assert!(first.oidc_subject.is_none() && first.oidc_issuer.is_none());
    assert_eq!(firemage_queries::users(&db).await.unwrap().len(), 1);
}

#[tokio::test]
async fn direct_owner_refuses_a_directory_whose_direct_user_is_someone_else() {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    firemage_queries::add_user(&db, "direct".into(), Some("hash".into()), true, None)
        .await
        .unwrap();
    let error = ensure_direct_owner(&db).await.unwrap_err().to_string();
    assert!(error.contains("user named direct"), "{error}");
}

#[tokio::test]
async fn last_admin_and_security_changes_revoke_credentials() {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let admin = firemage_queries::add_user(&db, "admin".into(), Some("hash".into()), true, None)
        .await
        .unwrap();
    let mut disabled = admin.clone();
    disabled.disabled = true;
    assert!(
        firemage_queries::update_user(&db, disabled.clone())
            .await
            .is_err()
    );
    assert!(firemage_queries::remove_user(&db, &admin.id).await.is_err());
    let other = firemage_queries::add_user(&db, "other".into(), Some("hash".into()), true, None)
        .await
        .unwrap();
    firemage_queries::insert_credential(
        &db,
        &admin.id,
        "token-hash".into(),
        "api",
        "runner",
        firemage_queries::now() + 600,
    )
    .await
    .unwrap();
    firemage_queries::update_user(&db, disabled).await.unwrap();
    assert!(
        firemage_queries::authenticate(&db, "token-hash")
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        firemage_queries::api_tokens(&db, &admin.id)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(firemage_queries::remove_user(&db, &other.id).await.is_err());
    firemage_queries::remove_user(&db, &admin.id).await.unwrap();
}

#[tokio::test]
async fn remove_user_names_every_restricting_resource() {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    firemage_queries::add_user(&db, "admin".into(), None, true, None)
        .await
        .unwrap();
    let user = firemage_queries::add_user(&db, "user".into(), None, false, None)
        .await
        .unwrap();
    let provider: firemage_wire::CredentialProviderInput = serde_json::from_value(
        serde_json::json!({"name":"imds", "source":{"kind":"ec2-imds-v2", "profile":"role"}}),
    )
    .unwrap();
    let provider = firemage_queries::insert_credential_provider(&db, &user.id, &provider)
        .await
        .unwrap();
    let proxy: firemage_wire::UpstreamProxyInput = serde_json::from_value(
        serde_json::json!({"alias":"corp", "proxy":{"url":"http://proxy.example:3128"}}),
    )
    .unwrap();
    let proxy = firemage_queries::insert_upstream_proxy(&db, &user.id, &proxy)
        .await
        .unwrap();
    let error = firemage_queries::remove_user(&db, &user.id)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("credential providers"), "{error}");
    assert!(error.contains("upstream proxies"), "{error}");
    assert!(!error.contains("FOREIGN KEY"), "{error}");
    firemage_queries::delete_credential_provider(&db, &user.id, &provider.id)
        .await
        .unwrap();
    firemage_queries::delete_upstream_proxy(&db, &user.id, &proxy.id)
        .await
        .unwrap();
    firemage_queries::remove_user(&db, &user.id).await.unwrap();
}

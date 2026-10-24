use super::{body, send};
use axum::{Json, Router, http::StatusCode, routing::get};
use serde_json::{Value, json};

#[tokio::test]
async fn oidc_exchange_rejects_consumed_token_after_database_reopen() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let discovery = json!({"issuer":issuer,"jwks_uri":format!("{issuer}/keys")});
    let mock = Router::new()
        .route(
            "/.well-known/openid-configuration",
            get(move || async move { Json(discovery) }),
        )
        .route(
            "/keys",
            get(|| async {
                Json(serde_json::from_str::<Value>(include_str!("../test_jwks.json")).unwrap())
            }),
        );
    let task = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let directory = tempfile::tempdir().unwrap();
    let database = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("auth.db").display()
    );
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        outbound_private_hosts: Some(vec!["127.0.0.1".into()]),
        oidc_issuer: Some(issuer.clone()),
        oidc_client_id: Some("client".into()),
        ..Default::default()
    };
    let now = firemage_queries::now();
    let token = |nonce: &str| {
        let mut header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256);
        header.kid = Some("test-key".into());
        jsonwebtoken::encode(
            &header,
            &json!({
                "iss":issuer, "sub":"subject", "aud":"client", "iat":now,
                "exp":now+300, "nonce":nonce
            }),
            &jsonwebtoken::EncodingKey::from_rsa_pem(include_bytes!("../test_key.pem")).unwrap(),
        )
        .unwrap()
    };
    let used = token("first");
    let db = firemage_queries::connect(&database).await.unwrap();
    firemage_queries::add_user_with_issuer(
        &db,
        "federated".into(),
        None,
        false,
        Some("subject".into()),
        Some(issuer.clone()),
    )
    .await
    .unwrap();
    let router = crate::router(
        crate::App::new(firemage_runtime::Runtime::new(db.clone(), config.clone())).unwrap(),
    );
    let first = send(
        &router,
        "POST",
        "/v1/auth/oidc",
        &[],
        json!({"id_token":used}),
    )
    .await;
    assert_eq!(first.status(), StatusCode::OK);
    assert!(body(first).await["token"].is_string());
    let repeated = send(
        &router,
        "POST",
        "/v1/auth/oidc",
        &[],
        json!({"id_token":used}),
    )
    .await;
    assert_eq!(repeated.status(), StatusCode::BAD_REQUEST);
    drop(router);
    db.close().await.unwrap();

    let db = firemage_queries::connect(&database).await.unwrap();
    let router =
        crate::router(crate::App::new(firemage_runtime::Runtime::new(db, config)).unwrap());
    let replay = send(
        &router,
        "POST",
        "/v1/auth/oidc",
        &[],
        json!({"id_token":used}),
    )
    .await;
    assert_eq!(replay.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        body(replay).await["error"],
        "OIDC identity token was already used"
    );
    let fresh = send(
        &router,
        "POST",
        "/v1/auth/oidc",
        &[],
        json!({"id_token":token("second")}),
    )
    .await;
    assert_eq!(fresh.status(), StatusCode::OK);
    task.abort();
}

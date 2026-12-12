use super::control_plane::Fixture;
use axum::http::StatusCode;
use serde_json::json;

// Clearing a password leaves an OIDC-linked user OIDC-only; it needs another sign-in method
// and never combines with a new password.
#[tokio::test]
async fn clearing_a_password_keeps_only_oidc_sign_in() {
    let f = Fixture::new().await;
    let admin = f.login("alice").await;
    let hash = firemage_auth::hash_password("test-password-123").unwrap();
    let both = firemage_queries::add_user_with_issuer(
        &f.runtime.db,
        "federated".into(),
        Some(hash),
        false,
        Some("subject".into()),
        Some("https://identity.example.test".into()),
    )
    .await
    .unwrap();
    let login = json!({"username":"federated","password":"test-password-123"});
    let (status, _) = f
        .request("POST", "/v1/auth/login", None, login.clone())
        .await;
    assert_eq!(status, StatusCode::OK);
    let path = format!("/v1/users/{}", both.id);
    let edit = json!({"username":"federated","admin":false,"disabled":false,"oidc_subject":"subject","password":"another-password-1","clear_password":true});
    let (status, _) = f.request("PUT", &path, Some(&admin), edit).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let edit = json!({"username":"federated","admin":false,"disabled":false,"oidc_subject":"subject","clear_password":true});
    let (status, body) = f.request("PUT", &path, Some(&admin), edit).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = f.request("POST", "/v1/auth/login", None, login).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let only =
        firemage_queries::add_user(&f.runtime.db, "local".into(), Some("x".into()), false, None)
            .await
            .unwrap();
    let path = format!("/v1/users/{}", only.id);
    let edit = json!({"username":"local","admin":false,"disabled":false,"clear_password":true});
    let (status, _) = f.request("PUT", &path, Some(&admin), edit).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use tower::ServiceExt;

async fn status(router: &Router, method: &str, path: &str) -> StatusCode {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(
            r#"{"username":"admin","password":"wrong-password-123"}"#,
        ))
        .unwrap();
    router.clone().oneshot(request).await.unwrap().status()
}

// Every unauthenticated login-adjacent route draws on one budget, including OIDC
// discovery, which otherwise performs an outbound fetch per request.
#[tokio::test]
async fn oidc_configuration_shares_the_login_budget() {
    let directory = tempfile::tempdir().unwrap();
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        ..Default::default()
    };
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let router = firemage_server::router(
        firemage_server::App::new(firemage_runtime::Runtime::new(db, config)).unwrap(),
    );
    for _ in 0..30 {
        assert_eq!(
            status(&router, "GET", "/v1/auth/oidc").await,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        status(&router, "GET", "/v1/auth/oidc").await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        status(&router, "POST", "/v1/auth/login").await,
        StatusCode::TOO_MANY_REQUESTS
    );
}

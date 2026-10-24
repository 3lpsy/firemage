use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use tower::ServiceExt;

const GLOBAL_LIMIT: usize = 300;
const USER_LIMIT: usize = 10;
const PASSWORD: &str = "test-password-123";

async fn router(usernames: &[&str]) -> Router {
    let directory = tempfile::tempdir().unwrap();
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        ..Default::default()
    };
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let hash = firemage_auth::hash_password(PASSWORD).unwrap();
    for name in usernames {
        firemage_queries::add_user(&db, (*name).into(), Some(hash.clone()), false, None)
            .await
            .unwrap();
    }
    firemage_server::router(
        firemage_server::App::new(firemage_runtime::Runtime::new(db, config)).unwrap(),
    )
}

async fn call(router: &Router, method: &str, path: &str, body: String) -> (StatusCode, String) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn login(router: &Router, username: &str, password: &str) -> (StatusCode, String) {
    let body = serde_json::json!({"username": username, "password": password}).to_string();
    call(router, "POST", "/v1/auth/login", body).await
}

async fn discovery(router: &Router) -> StatusCode {
    call(router, "GET", "/v1/auth/oidc", String::new()).await.0
}

// Password attempts are budgeted per submitted username, so exhausting one name neither
// locks out another user nor reveals whether the flooded name exists.
#[tokio::test]
async fn username_budget_isolates_users_and_hides_existence() {
    let router = router(&["alice", "bob"]).await;
    for _ in 0..USER_LIMIT {
        assert_eq!(
            login(&router, "alice", "wrong-password-123").await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    let (status, alice) = login(&router, "alice", PASSWORD).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(login(&router, "bob", PASSWORD).await.0, StatusCode::OK);
    for _ in 0..USER_LIMIT {
        assert_eq!(
            login(&router, "ghost", "wrong-password-123").await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    let (status, ghost) = login(&router, "ghost", "wrong-password-123").await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(alice, ghost);
}

// OIDC discovery has no username, so it draws on the global backstop only; once that is
// spent every login-adjacent route answers 429, password login included.
#[tokio::test]
async fn oidc_configuration_shares_the_global_budget() {
    let router = router(&[]).await;
    for _ in 0..GLOBAL_LIMIT {
        assert_eq!(discovery(&router).await, StatusCode::BAD_REQUEST);
    }
    assert_eq!(discovery(&router).await, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        login(&router, "admin", "wrong-password-123").await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
}

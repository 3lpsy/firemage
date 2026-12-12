use axum::{
    Router,
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Request, StatusCode},
};
use std::net::SocketAddr;
use tower::ServiceExt;

const GLOBAL_LIMIT: usize = 300;
const PEER_LIMIT: usize = 30;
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

// `peer` stands in for the TCP listener's connect info; without it the caller is local.
async fn call(
    router: &Router,
    peer: Option<SocketAddr>,
    method: &str,
    path: &str,
    body: String,
) -> (StatusCode, String) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();
    if let Some(peer) = peer {
        request.extensions_mut().insert(ConnectInfo(peer));
    }
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn login_from(
    router: &Router,
    peer: Option<SocketAddr>,
    username: &str,
    password: &str,
) -> (StatusCode, String) {
    let body = serde_json::json!({"username": username, "password": password}).to_string();
    call(router, peer, "POST", "/v1/auth/login", body).await
}

async fn login(router: &Router, username: &str, password: &str) -> (StatusCode, String) {
    login_from(router, None, username, password).await
}

async fn discovery(router: &Router) -> StatusCode {
    call(router, None, "GET", "/v1/auth/oidc", String::new())
        .await
        .0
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

// A host without OIDC refuses OIDC discovery before charging, so it cannot drain logins.
#[tokio::test]
async fn oidc_discovery_without_oidc_spends_no_login_budget() {
    let router = router(&["alice"]).await;
    for _ in 0..=GLOBAL_LIMIT {
        assert_eq!(discovery(&router).await, StatusCode::BAD_REQUEST);
    }
    assert_eq!(login(&router, "alice", PASSWORD).await.0, StatusCode::OK);
}

// One remote peer's flood of names is refused at its own window; other peers still sign in.
#[tokio::test]
async fn a_flooding_peer_cannot_lock_out_other_peers() {
    let router = router(&["alice"]).await;
    let flood: SocketAddr = "100.64.0.9:40000".parse().unwrap();
    let wrong = "wrong-password-123";
    for attempt in 0..PEER_LIMIT {
        let name = format!("ghost-{attempt}");
        let (status, _) = login_from(&router, Some(flood), &name, wrong).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(
        login_from(&router, Some(flood), "alice", PASSWORD).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    let other: SocketAddr = "100.64.0.10:40000".parse().unwrap();
    assert_eq!(
        login_from(&router, Some(other), "alice", PASSWORD).await.0,
        StatusCode::OK
    );
}

//! The request log: levels by outcome and caller, and nothing secret at any level.
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use tower::ServiceExt;
use tracing::Level;

const PASSWORD: &str = "test-password-123";
const SENTINEL: &str = "sentinel-0123456789abcdef";

async fn router() -> Router {
    let directory = tempfile::tempdir().unwrap();
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        ..Default::default()
    };
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let hash = firemage_auth::hash_password(PASSWORD).unwrap();
    firemage_queries::add_user(&db, "alice".into(), Some(hash), false, None)
        .await
        .unwrap();
    firemage_server::router(
        firemage_server::App::new(firemage_runtime::Runtime::new(db, config)).unwrap(),
    )
}

async fn call(
    router: &Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: String,
) -> (StatusCode, String) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn token(router: &Router) -> String {
    let body = serde_json::json!({"username": "alice", "password": PASSWORD}).to_string();
    let (status, reply) = call(router, "POST", "/v1/auth/login", None, body).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    serde_json::from_str::<serde_json::Value>(&reply).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The request log's completion lines for `route`; other events in the span are skipped.
fn requests(text: &str, route: &str) -> Vec<String> {
    let (alone, followed) = (format!("route={route}}}"), format!("route={route} "));
    text.lines()
        .filter(|line| line.contains("request_log:"))
        .filter(|line| line.contains(&alone) || line.contains(&followed))
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn mutations_log_at_info_with_route_and_user_and_reads_stay_at_debug() {
    let router = router().await;
    let reader = token(&router).await;
    let leaving = token(&router).await;
    let (guard, captured) = firemage_logging::capture(Level::INFO);
    let (status, _) = call(
        &router,
        "POST",
        "/v1/auth/logout",
        Some(&leaving),
        String::new(),
    )
    .await;
    assert!(status.is_success(), "{status}");
    let (status, _) = call(&router, "GET", "/v1/vms", Some(&reader), String::new()).await;
    assert_eq!(status, StatusCode::OK);
    drop(guard);
    let text = captured.text();
    let logout = requests(&text, "/v1/auth/logout");
    assert_eq!(logout.len(), 1, "{text}");
    for expected in [" INFO ", "status=", "user=", "method=POST"] {
        assert!(logout[0].contains(expected), "{expected}: {text}");
    }
    assert!(requests(&text, "/v1/vms").is_empty(), "{text}");
}

#[tokio::test]
async fn rejected_input_logs_at_info_only_for_authenticated_callers_and_never_quotes_it() {
    let router = router().await;
    let token = token(&router).await;
    let (guard, captured) = firemage_logging::capture(Level::TRACE);
    let body = serde_json::json!({"name": 7, "subnet": SENTINEL}).to_string();
    let (anonymous, _) = call(&router, "POST", "/v1/networks", None, body.clone()).await;
    let wrong_type = serde_json::json!({"name": "lab", "policy": {"mode": SENTINEL}}).to_string();
    let (status, reply) = call(&router, "POST", "/v1/networks", Some(&token), wrong_type).await;
    drop(guard);
    assert_eq!(anonymous, StatusCode::UNAUTHORIZED);
    assert!(
        status.is_client_error() && reply.contains(SENTINEL),
        "{status} {reply}"
    );
    let text = captured.text();
    let lines = requests(&text, "/v1/networks");
    assert_eq!(lines.len(), 2, "{text}");
    assert!(
        lines[0].contains("DEBUG") && lines[0].contains("status=401"),
        "{text}"
    );
    assert!(
        lines[1].contains(" INFO ") && lines[1].contains("status=4"),
        "{text}"
    );
    assert!(!text.contains(SENTINEL), "{text}");
}

#[tokio::test]
async fn credentials_and_queries_never_reach_the_log() {
    let router = router().await;
    let (guard, captured) = firemage_logging::capture(Level::TRACE);
    let path = format!("/v1/vms?token={SENTINEL}");
    let (status, _) = call(&router, "GET", &path, Some(SENTINEL), String::new()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let body = serde_json::json!({"username": SENTINEL, "password": SENTINEL}).to_string();
    let (status, _) = call(&router, "POST", "/v1/auth/login", None, body).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    drop(guard);
    let text = captured.text();
    assert!(
        text.contains("route=/v1/vms") && text.contains("route=/v1/auth/login"),
        "{text}"
    );
    assert!(
        !text.contains(SENTINEL) && !text.contains("token="),
        "{text}"
    );
}

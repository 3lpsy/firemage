use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn request(
    router: &Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&body).unwrap_or_else(|_| json!(String::from_utf8_lossy(&body))),
    )
}
#[tokio::test]
async fn catalog_pages_validate_queries_and_preserve_authorized_totals() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let hash = firemage_auth::hash_password("test-password-123").unwrap();
    let reader = firemage_queries::add_user(&db, "reader".into(), Some(hash.clone()), false, None)
        .await
        .unwrap();
    let admin = firemage_queries::add_user(&db, "admin".into(), Some(hash), true, None)
        .await
        .unwrap();
    for (owner, name) in [(&reader.id, "visible"), (&admin.id, "private")] {
        firemage_queries::insert_vm(
            &db,
            owner,
            name,
            json!({"name":name}).to_string(),
            format!("/tmp/{name}.sock"),
        )
        .await
        .unwrap();
        firemage_queries::record_activity(&db, owner, name, "vm.create", name)
            .await
            .unwrap();
    }
    let runtime = firemage_runtime::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            kernel_dir: Some(directory.path().join("kernels")),
            asset_dir: Some(directory.path().join("assets")),
            ..Default::default()
        },
    );
    let router = firemage_server::router(firemage_server::App::new(runtime).unwrap());
    let (_, login) = request(
        &router,
        "POST",
        "/v1/auth/login",
        None,
        json!({"username":"reader","password":"test-password-123"}),
    )
    .await;
    let token = Some(login["token"].as_str().unwrap());
    let (status, page) = request(
        &router,
        "GET",
        "/v1/vms/page?page=1&per_page=10&search=visible&state=defined&kind=persistent",
        token,
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["resource_total"], 1);
    assert_eq!(page["total"], 1);
    assert_eq!(page["items"][0]["spec"]["name"], "visible");
    for path in [
        "/v1/vms/page?page=0",
        "/v1/assets/page?per_page=501",
        "/v1/kernels/page?search=%00",
        "/v1/vms/page?bogus=1",
    ] {
        assert_eq!(
            request(&router, "GET", path, token, Value::Null).await.0,
            StatusCode::BAD_REQUEST,
            "{path}"
        );
    }
    for path in [
        "/v1/vms/page",
        "/v1/assets/page",
        "/v1/kernels/page",
        "/v1/activity/page",
    ] {
        assert_eq!(
            request(&router, "GET", path, None, Value::Null).await.0,
            StatusCode::UNAUTHORIZED,
            "{path}"
        );
    }
    let (status, page) = request(&router, "GET", "/v1/activity/page", token, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["actor"] != "private")
    );
}

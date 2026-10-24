use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn read(router: &Router, path: &str, token: Option<&str>) -> (StatusCode, Value) {
    let mut request = Request::builder().uri(path);
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn mount_progress_is_readonly_and_scoped_to_the_vm_owner_or_admin() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let mut users = vec![];
    for (name, admin) in [("owner", false), ("other", false), ("admin", true)] {
        let user = firemage_queries::add_user(&db, name.into(), None, admin, None)
            .await
            .unwrap();
        firemage_queries::insert_credential(
            &db,
            &user.id,
            firemage_auth::token_hash(name),
            "session",
            "test",
            firemage_queries::now() + 600,
        )
        .await
        .unwrap();
        users.push(user);
    }
    let row = firemage_queries::insert_vm(
        &db,
        &users[0].id,
        "progress",
        json!({
            "name": "progress", "metadata": {"private": "private-source-value"}
        })
        .to_string(),
        directory
            .path()
            .join("absent.sock")
            .to_str()
            .unwrap()
            .into(),
    )
    .await
    .unwrap();
    let runtime = firemage_runtime::Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let router = firemage_server::router(firemage_server::App::new(runtime).unwrap());
    let path = format!("/v1/vms/{}/mounts/status", row.id);
    assert_eq!(read(&router, &path, None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(
        read(&router, &path, Some("other")).await.0,
        StatusCode::NOT_FOUND
    );
    for token in ["owner", "admin"] {
        let (status, progress) = read(&router, &path, Some(token)).await;
        assert_eq!(status, StatusCode::OK, "{progress}");
        assert_eq!(progress["availability"], "stopped");
        assert_eq!(progress["mounts"], json!([]));
        assert!(!progress.to_string().contains("private-source-value"));
    }
    let diagnostics = format!("/v1/vms/{}/mounts/diagnostics", row.id);
    assert_eq!(
        read(&router, &diagnostics, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        read(&router, &diagnostics, Some("other")).await.0,
        StatusCode::NOT_FOUND
    );
    for token in ["owner", "admin"] {
        assert_eq!(
            read(&router, &diagnostics, Some(token)).await,
            (StatusCode::OK, json!([]))
        );
    }
    let missing = "22222222-2222-4222-8222-222222222222";
    let retry = format!("/v1/vms/{}/mounts/{missing}/retry", row.id);
    for (token, expected) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some("owner"), StatusCode::FORBIDDEN),
        (Some("other"), StatusCode::FORBIDDEN),
        (Some("admin"), StatusCode::BAD_REQUEST),
    ] {
        let mut request = Request::builder()
            .method("POST")
            .uri(&retry)
            .header("content-type", "application/json");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let response = router
            .clone()
            .oneshot(request.body(Body::from("{}")).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{token:?}");
    }
    assert_eq!(
        firemage_queries::vm(&db, &users[0].id, &row.id)
            .await
            .unwrap(),
        row
    );
}

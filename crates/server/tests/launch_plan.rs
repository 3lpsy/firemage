use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn request(router: &Router, path: &str, token: Option<&str>) -> (StatusCode, String) {
    let mut builder = Request::builder().method("GET").uri(path);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn launch_plan_is_owner_or_admin_scoped_and_redacts_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let hash = firemage_auth::hash_password("test-password-123").unwrap();
    let mut users = Vec::new();
    for (name, admin) in [("admin", true), ("owner", false), ("other", false)] {
        users.push(
            firemage_queries::add_user(&db, name.into(), Some(hash.clone()), admin, None)
                .await
                .unwrap(),
        );
    }
    let runtime = firemage_runtime::Runtime::new(
        db.clone(),
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            ..Default::default()
        },
    );
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&users[1].id, "auth-file", "private-file-value")
        .await
        .unwrap();
    let vm = runtime.define(&users[1].id, serde_json::from_value(json!({
        "name":"owned", "secret_attachments":[{"secret":"auth-file","destination":"/root/auth.json"}],
        "environment":{"TOKEN":{"secret":"auth-file"}}
    })).unwrap()).await.unwrap();
    let router = firemage_server::router(firemage_server::App::new(runtime).unwrap());
    let mut tokens = Vec::new();
    for name in ["admin", "owner", "other"] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"username":name,"password":"test-password-123"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let value: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        tokens.push(value["token"].as_str().unwrap().to_owned());
    }
    let path = format!("/v1/vms/{}/launch-plan", vm.id);
    assert_eq!(
        request(&router, &path, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(&router, &path, Some(&tokens[2])).await.0,
        StatusCode::NOT_FOUND
    );
    for token in &tokens[..2] {
        let (status, body) = request(&router, &path, Some(token)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let plan: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(plan["calls"][0]["path"], "/machine-config");
        assert_eq!(plan["command"][0], "jailer");
        assert!(body.contains("secret auth-file") && !body.contains("private-file-value"));
    }
    assert!(!dir.path().join("vms").exists());
}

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
    revisions: &[&str],
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    for revision in revisions {
        request = request.header("if-match", *revision);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn vm_revisions_are_paired_and_enforced_for_updates_and_imports() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let mut owners = Vec::new();
    for (name, admin) in [("admin", true), ("owner", false), ("other", false)] {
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
        owners.push(user.id);
    }
    let runtime = firemage_runtime::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    let vm = runtime
        .define(
            &owners[1],
            serde_json::from_value(json!({"name":"revision-test"})).unwrap(),
        )
        .await
        .unwrap();
    let router = firemage_server::router(firemage_server::App::new(runtime).unwrap());
    let path = format!("/v1/vms/{}", vm.id);
    let status_path = format!("{path}/update-status");
    for (token, expected) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some("other"), StatusCode::NOT_FOUND),
        (Some("owner"), StatusCode::OK),
    ] {
        assert_eq!(
            request(&router, "GET", &status_path, token, Value::Null, &[])
                .await
                .0,
            expected
        );
    }
    let (_, initial) = request(&router, "GET", &path, Some("owner"), Value::Null, &[]).await;
    let revision = initial["spec_revision"].as_str().unwrap();
    let typed: firemage_wire::VmSpec = serde_json::from_value(initial["spec"].clone()).unwrap();
    assert_eq!(revision, firemage_wire::vm_spec_revision(&typed).unwrap());
    let mut spec = initial["spec"].clone();
    spec["name"] = json!("changed");
    assert_eq!(
        request(
            &router,
            "PUT",
            &path,
            Some("owner"),
            spec.clone(),
            &[revision]
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    for headers in [vec!["*"], vec!["W/\"invalid\""], vec![revision, revision]] {
        assert_eq!(
            request(&router, "PUT", &path, Some("admin"), spec.clone(), &headers)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }
    let quoted = format!("\"{revision}\"");
    let (code, saved) = request(
        &router,
        "PUT",
        &path,
        Some("admin"),
        spec.clone(),
        &[&quoted],
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{saved}");
    assert_ne!(saved["spec_revision"], revision);
    spec["name"] = json!("stale");
    assert_eq!(
        request(&router, "PUT", &path, Some("admin"), spec, &[revision])
            .await
            .0,
        StatusCode::CONFLICT
    );
    let import = json!({"toml":"version = 1\n[vm]\nname = \"stale-import\""});
    assert_eq!(
        request(
            &router,
            "PUT",
            &format!("{path}/config"),
            Some("admin"),
            import,
            &[revision]
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (_, current) = request(&router, "GET", &path, Some("owner"), Value::Null, &[]).await;
    assert_eq!(current["spec"], saved["spec"]);
    for (token, expected) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some("owner"), StatusCode::FORBIDDEN),
        (Some("other"), StatusCode::FORBIDDEN),
    ] {
        assert_eq!(
            request(
                &router,
                "PATCH",
                &format!("{path}/monitoring"),
                token,
                json!({"network":false}),
                &[]
            )
            .await
            .0,
            expected
        );
    }
}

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
    bytes: Vec<u8>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::from(bytes)).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        },
    )
}

#[tokio::test]
async fn assets_http_enforces_owner_permissions_upload_limits_and_reference_protection() {
    let directory = tempfile::tempdir().unwrap();
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        asset_dir: Some(directory.path().join("assets")),
        asset_max_bytes: Some(9 * 1024 * 1024),
        kernel_dir: Some(directory.path().join("kernels")),
        ..Default::default()
    };
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let hash = firemage_auth::hash_password("test-password-123").unwrap();
    for (name, admin) in [("admin", true), ("other", true), ("reader", false)] {
        firemage_queries::add_user(&db, name.into(), Some(hash.clone()), admin, None)
            .await
            .unwrap();
    }
    let router = firemage_server::router(
        firemage_server::App::new(firemage_runtime::Runtime::new(db, config)).unwrap(),
    );
    assert_eq!(
        request(&router, "GET", "/v1/assets", None, vec![]).await.0,
        StatusCode::UNAUTHORIZED
    );
    let mut tokens = Vec::new();
    for username in ["admin", "other", "reader"] {
        let (status, response) = request(
            &router,
            "POST",
            "/v1/auth/login",
            None,
            json!({"username": username, "password": "test-password-123"})
                .to_string()
                .into_bytes(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{response}");
        tokens.push(response["token"].as_str().unwrap().to_owned());
    }
    let admin = Some(tokens[0].as_str());
    let other = Some(tokens[1].as_str());
    let reader = Some(tokens[2].as_str());
    let remote = json!({"alias":"remote", "filename":"config.json", "url":"https://127.0.0.1/config.json", "connection":{"route":{"mode":"direct"}}});
    for (token, expected) in [
        (None, StatusCode::UNAUTHORIZED),
        (reader, StatusCode::FORBIDDEN),
        // A private destination the host does not allowlist is a policy refusal.
        (admin, StatusCode::FORBIDDEN),
    ] {
        let (status, response) = request(
            &router,
            "POST",
            "/v1/assets/import",
            token,
            remote.to_string().into_bytes(),
        )
        .await;
        assert_eq!(status, expected, "{response}");
        assert!(
            token != admin || response.to_string().contains("public destination"),
            "{response}"
        );
    }
    for mut invalid in [
        json!({"filename":"config.json", "url":"https://example.com/config.json"}),
        json!({"alias":"remote", "filename":"../escape", "url":"https://example.com/config.json"}),
        json!({"alias":"remote", "filename":"config.json", "url":"file:///etc/passwd"}),
        json!({"alias":"remote", "filename":"config.json", "url":"https://example.com/config.json", "sha256":"invalid"}),
    ] {
        invalid["connection"] = json!({"route":{"mode":"direct"}});
        let (status, _) = request(
            &router,
            "POST",
            "/v1/assets/import",
            admin,
            invalid.to_string().into_bytes(),
        )
        .await;
        assert!(
            status.is_client_error(),
            "invalid remote asset was accepted"
        );
    }
    assert_eq!(
        request(&router, "GET", "/v1/assets", admin, vec![]).await.1,
        json!([])
    );
    assert_eq!(
        request(&router, "GET", "/v1/assets/limits", None, vec![])
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, limits) = request(&router, "GET", "/v1/assets/limits", reader, vec![]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(limits["max_bytes"], 9 * 1024 * 1024);
    let upload = "/v1/assets?alias=review-config&filename=config.json";
    assert_eq!(
        request(&router, "POST", upload, reader, vec![]).await.0,
        StatusCode::FORBIDDEN
    );
    // Asset uploads may exceed the API's ordinary 8 MiB request limit.
    let (status, asset) = request(&router, "POST", upload, admin, vec![1; 9 * 1024 * 1024]).await;
    assert_eq!(status, StatusCode::OK, "{asset}");
    assert_eq!(asset["size_bytes"], 9 * 1024 * 1024);
    let id = asset["id"].as_str().unwrap();
    let path = format!("/v1/assets/{id}");
    assert_eq!(
        request(&router, "POST", upload, admin, vec![]).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        request(&router, "POST", upload, other, vec![]).await.0,
        StatusCode::OK
    );
    assert_eq!(
        request(&router, "GET", "/v1/assets", reader, vec![])
            .await
            .1,
        json!([])
    );
    assert_eq!(
        request(&router, "GET", &format!("{path}/content"), other, vec![])
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(
            &router,
            "PUT",
            &path,
            other,
            json!({"alias":"stolen"}).to_string().into_bytes()
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(&router, "DELETE", &path, other, vec![]).await.0,
        StatusCode::NOT_FOUND
    );
    let spec = json!({"name":"review", "attachments":[{"asset_id":id,"destination":"/root/.config/opencode/opencode.json"}]}).to_string().into_bytes();
    assert_eq!(
        request(&router, "POST", "/v1/vms", other, spec.clone())
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let (status, vm) = request(&router, "POST", "/v1/vms", admin, spec).await;
    assert_eq!(status, StatusCode::OK, "{vm}");
    assert_eq!(vm["state"], "defined");
    let (status, renamed) = request(
        &router,
        "PUT",
        &path,
        admin,
        json!({"alias":"config-v2"}).to_string().into_bytes(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["id"], id);
    assert_eq!(renamed["vm_count"], 1);
    assert_eq!(
        request(&router, "DELETE", &path, admin, vec![]).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        request(
            &router,
            "DELETE",
            &format!("/v1/vms/{}", vm["id"].as_str().unwrap()),
            admin,
            vec![]
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(&router, "DELETE", &path, admin, vec![]).await.0,
        StatusCode::NO_CONTENT
    );
    assert!(!directory.path().join("assets").join(id).exists());
    let (status, error) =
        request(&router, "POST", upload, admin, vec![0; 9 * 1024 * 1024 + 1]).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{error}");
}

#[tokio::test]
async fn replacing_asset_content_keeps_identity_and_enforces_owner_and_size_limits() {
    let directory = tempfile::tempdir().unwrap();
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        asset_dir: Some(directory.path().join("assets")),
        asset_max_bytes: Some(16),
        kernel_dir: Some(directory.path().join("kernels")),
        ..Default::default()
    };
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let hash = firemage_auth::hash_password("test-password-123").unwrap();
    for (name, admin) in [("admin", true), ("other", true), ("reader", false)] {
        firemage_queries::add_user(&db, name.into(), Some(hash.clone()), admin, None)
            .await
            .unwrap();
    }
    let router = firemage_server::router(
        firemage_server::App::new(firemage_runtime::Runtime::new(db, config)).unwrap(),
    );
    let mut tokens = Vec::new();
    for username in ["admin", "other", "reader"] {
        let (_, response) = request(
            &router,
            "POST",
            "/v1/auth/login",
            None,
            json!({"username": username, "password": "test-password-123"})
                .to_string()
                .into_bytes(),
        )
        .await;
        tokens.push(response["token"].as_str().unwrap().to_owned());
    }
    let admin = Some(tokens[0].as_str());
    let other = Some(tokens[1].as_str());
    let reader = Some(tokens[2].as_str());
    let (status, asset) = request(
        &router,
        "POST",
        "/v1/assets?alias=review-config&filename=config.json",
        admin,
        b"version one".to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{asset}");
    let id = asset["id"].as_str().unwrap();
    let content = format!("/v1/assets/{id}/content");
    for (token, expected) in [
        (None, StatusCode::UNAUTHORIZED),
        (reader, StatusCode::FORBIDDEN),
        (other, StatusCode::NOT_FOUND),
    ] {
        let (status, response) = request(&router, "PUT", &content, token, b"stolen".to_vec()).await;
        assert_eq!(status, expected, "{response}");
    }
    let (status, _) = request(
        &router,
        "PUT",
        &format!("{content}?filename=../escape"),
        admin,
        b"v2".to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = request(&router, "PUT", &content, admin, vec![0; 17]).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    let (status, _) = request(
        &router,
        "GET",
        "/v1/assets/00000000-0000-4000-8000-000000000000/content",
        admin,
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, replaced) = request(
        &router,
        "PUT",
        &format!("{content}?filename=config-v2.json"),
        admin,
        b"version two!".to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replaced}");
    assert_eq!(replaced["id"], asset["id"]);
    assert_eq!(replaced["alias"], "review-config");
    assert_eq!(replaced["filename"], "config-v2.json");
    assert_eq!(replaced["size_bytes"], 12);
    assert_ne!(replaced["sha256"], asset["sha256"]);
    assert!(replaced["updated_at"].as_i64() >= asset["created_at"].as_i64());
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(&content)
                .header("authorization", format!("Bearer {}", tokens[0]))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(response.into_body(), 1024).await.unwrap().as_ref(),
        b"version two!"
    );
    let (_, activity) = request(&router, "GET", "/v1/activity", admin, vec![]).await;
    assert!(
        activity.to_string().contains("asset.replace"),
        "replacement was not logged: {activity}"
    );
}

#[tokio::test]
async fn import_over_keeps_identity_rejects_alias_mismatch_and_readers() {
    let directory = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("https://{}/model.bin", listener.local_addr().unwrap());
    let source = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        drop(socket);
    });
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        asset_dir: Some(directory.path().join("assets")),
        kernel_dir: Some(directory.path().join("kernels")),
        outbound_private_hosts: Some(vec!["127.0.0.1".into()]),
        ..Default::default()
    };
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let hash = firemage_auth::hash_password("test-password-123").unwrap();
    for (name, admin) in [("admin", true), ("other", true), ("reader", false)] {
        firemage_queries::add_user(&db, name.into(), Some(hash.clone()), admin, None)
            .await
            .unwrap();
    }
    let router = firemage_server::router(
        firemage_server::App::new(firemage_runtime::Runtime::new(db.clone(), config)).unwrap(),
    );
    let mut tokens = Vec::new();
    for username in ["admin", "other", "reader"] {
        let (_, response) = request(
            &router,
            "POST",
            "/v1/auth/login",
            None,
            json!({"username": username, "password": "test-password-123"})
                .to_string()
                .into_bytes(),
        )
        .await;
        tokens.push(response["token"].as_str().unwrap().to_owned());
    }
    let admin = Some(tokens[0].as_str());
    let other = Some(tokens[1].as_str());
    let reader = Some(tokens[2].as_str());
    let (status, asset) = request(
        &router,
        "POST",
        "/v1/assets?alias=model&filename=model.bin",
        admin,
        b"version one".to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{asset}");
    let id = asset["id"].as_str().unwrap();
    let path = format!("/v1/assets/{id}/import");
    let body = |alias: &str, sha256: Value| {
        json!({"alias": alias, "filename": "model.bin",
               "url": url, "connection":{"route":{"mode":"direct"}}, "sha256": sha256})
        .to_string()
        .into_bytes()
    };
    let (_, me) = request(&router, "GET", "/v1/me", admin, vec![]).await;
    // Model retained import provenance; only an identical source and pin skip the download.
    firemage_queries::set_resource_source(
        &db,
        firemage_wire::ResourceSourceKind::FileAsset,
        id,
        me["id"].as_str().unwrap(),
        None,
        Some(&firemage_wire::RemoteResourceSource {
            auth: Default::default(),
            git: None,
            resolved_commit: None,
            url: url.clone(),
            sha256: Some(asset["sha256"].as_str().unwrap().into()),
            connection: firemage_wire::OutboundConnection::direct(),
        }),
    )
    .await
    .unwrap();
    let unchanged = body("model", asset["sha256"].clone());
    for (token, expected) in [
        (None, StatusCode::UNAUTHORIZED),
        (reader, StatusCode::FORBIDDEN),
        (other, StatusCode::NOT_FOUND),
    ] {
        let (status, response) = request(&router, "PUT", &path, token, unchanged.clone()).await;
        assert_eq!(status, expected, "{response}");
    }
    let (status, response) = request(
        &router,
        "PUT",
        &path,
        admin,
        body("renamed", asset["sha256"].clone()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
    assert!(response["error"].as_str().unwrap().contains("alias"));
    let (status, response) = request(
        &router,
        "PUT",
        &path,
        admin,
        json!({"alias": "model", "filename": "model.bin", "url": url, "connection":{"route":{"mode":"direct"}}, "sha256": "invalid"})
            .to_string()
            .into_bytes(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
    let (status, same) = request(&router, "PUT", &path, admin, unchanged).await;
    assert_eq!(status, StatusCode::OK, "{same}");
    assert_eq!(same["id"], asset["id"]);
    assert_eq!(same["alias"], "model");
    assert_eq!(same["filename"], "model.bin");
    assert_eq!(same["sha256"], asset["sha256"]);
    assert!(!source.is_finished(), "cached import contacted its source");
    // A different pin reaches the source, which closes the connection without serving content.
    let (status, response) = request(
        &router,
        "PUT",
        &path,
        admin,
        body("model", json!("0".repeat(64))),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{response}");
    tokio::time::timeout(std::time::Duration::from_secs(5), source)
        .await
        .expect("changed pin did not contact its source")
        .unwrap();
    let (_, listed) = request(&router, "GET", "/v1/assets", admin, vec![]).await;
    assert_eq!(listed[0]["sha256"], asset["sha256"]);
    let (_, activity) = request(&router, "GET", "/v1/activity", admin, vec![]).await;
    assert!(
        activity.to_string().contains("asset.replace"),
        "import-over was not logged: {activity}"
    );
}

// A declared length over the limit is refused before the body is read; this body never ends.
#[tokio::test]
async fn oversized_declared_uploads_are_refused_before_the_body_is_read() {
    let directory = tempfile::tempdir().unwrap();
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        asset_dir: Some(directory.path().join("assets")),
        asset_max_bytes: Some(16),
        kernel_dir: Some(directory.path().join("kernels")),
        ..Default::default()
    };
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let hash = firemage_auth::hash_password("test-password-123").unwrap();
    firemage_queries::add_user(&db, "admin".into(), Some(hash), true, None)
        .await
        .unwrap();
    let router = firemage_server::router(
        firemage_server::App::new(firemage_runtime::Runtime::new(db, config)).unwrap(),
    );
    let (_, session) = request(
        &router,
        "POST",
        "/v1/auth/login",
        None,
        json!({"username": "admin", "password": "test-password-123"})
            .to_string()
            .into_bytes(),
    )
    .await;
    let token = session["token"].as_str().unwrap();
    for (method, path, length) in [
        ("POST", "/v1/assets?alias=large&filename=large.bin", 17),
        (
            "PUT",
            "/v1/kernels/vmlinux/content?alias=stable",
            firemage_wire::KERNEL_MAX_BYTES + 1,
        ),
    ] {
        let pending = futures_util::stream::pending::<Result<axum::body::Bytes, std::io::Error>>();
        let upload = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {token}"))
            .header("content-length", length)
            .body(Body::from_stream(pending))
            .unwrap();
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            router.clone().oneshot(upload),
        )
        .await
        .expect("the refusal must not wait for the body")
        .unwrap();
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE, "{path}");
    }
}

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderMap, Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

async fn send(
    router: &Router,
    method: &str,
    path: &str,
    token: &str,
    if_match: Option<&str>,
    body: Vec<u8>,
) -> Reply {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"));
    if let Some(value) = if_match {
        builder = builder.header("if-match", value);
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let (status, headers) = (response.status(), response.headers().clone());
    let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    let body = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!(bytes.to_vec()));
    Reply {
        status,
        headers,
        body,
    }
}

async fn router_and_tokens() -> (tempfile::TempDir, Router, Vec<String>) {
    let directory = tempfile::tempdir().unwrap();
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        asset_dir: Some(directory.path().join("assets")),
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
        let login = json!({"username": username, "password": "test-password-123"});
        let request = Request::post("/v1/auth/login")
            .header("content-type", "application/json")
            .body(Body::from(login.to_string()))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        tokens.push(body["token"].as_str().unwrap().to_owned());
    }
    (directory, router, tokens)
}

#[tokio::test]
async fn text_routes_enforce_ownership_admin_and_if_match() {
    let (_directory, router, tokens) = router_and_tokens().await;
    let [admin, other, reader] = [&tokens[0], &tokens[1], &tokens[2]];
    let upload = "/v1/assets?alias=init&filename=init.sh";
    let asset = send(
        &router,
        "POST",
        upload,
        admin,
        None,
        b"echo one\r\n".to_vec(),
    )
    .await;
    let (id, sha256) = (asset.body["id"].as_str().unwrap(), &asset.body["sha256"]);
    let path = format!("/v1/assets/{id}/text");

    let read = send(&router, "GET", &path, admin, None, vec![]).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    assert_eq!(
        read.headers["etag"],
        format!("\"{}\"", sha256.as_str().unwrap())
    );
    assert_eq!(read.headers["cache-control"], "no-store");
    assert_eq!(
        read.body["text"],
        json!({"content": "echo one\n", "line_endings": "crlf"})
    );
    assert_eq!(read.body["reason"], Value::Null);
    for token in [other, reader] {
        let foreign = send(&router, "GET", &path, token, None, vec![]).await;
        assert_eq!(foreign.status, StatusCode::NOT_FOUND);
    }

    let body = || {
        json!({"content": "echo two\n", "line_endings": "crlf"})
            .to_string()
            .into_bytes()
    };
    let current = format!("\"{}\"", sha256.as_str().unwrap());
    let stale = format!("\"{}\"", "0".repeat(64));
    for (token, if_match, status) in [
        (reader, Some(current.as_str()), StatusCode::FORBIDDEN),
        (other, Some(current.as_str()), StatusCode::NOT_FOUND),
        (admin, None, StatusCode::BAD_REQUEST),
        (admin, Some("\"abc\""), StatusCode::BAD_REQUEST),
        (admin, Some(stale.as_str()), StatusCode::CONFLICT),
    ] {
        let reply = send(&router, "PUT", &path, token, if_match, body()).await;
        assert_eq!(reply.status, status, "{if_match:?}: {}", reply.body);
    }
    let saved = send(&router, "PUT", &path, admin, Some(&current), body()).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    assert_ne!(&saved.body["sha256"], sha256);
    assert_eq!(
        saved.headers["etag"],
        format!("\"{}\"", saved.body["sha256"].as_str().unwrap())
    );
    let content = format!("/v1/assets/{id}/content");
    let bytes = send(&router, "GET", &content, admin, None, vec![]).await;
    assert_eq!(bytes.body, json!(b"echo two\r\n".to_vec()));
    assert_eq!(bytes.headers["etag"], saved.headers["etag"]);
    assert_eq!(
        bytes.headers["content-disposition"],
        format!("attachment; filename=\"{id}\"; filename*=UTF-8''init.sh")
    );
    let activity = send(&router, "GET", "/v1/activity", admin, None, vec![]).await;
    assert!(activity.body.to_string().contains("asset.replace"));
}

#[tokio::test]
async fn binary_assets_read_as_not_editable_and_refuse_invalid_text() {
    let (_directory, router, tokens) = router_and_tokens().await;
    let admin = &tokens[0];
    let upload = "/v1/assets?alias=blob&filename=blob.bin";
    let asset = send(&router, "POST", upload, admin, None, vec![0, 1, 2]).await;
    let id = asset.body["id"].as_str().unwrap();
    let path = format!("/v1/assets/{id}/text");
    let read = send(&router, "GET", &path, admin, None, vec![]).await;
    assert_eq!(read.status, StatusCode::OK);
    assert_eq!(
        (&read.body["text"], &read.body["reason"]),
        (&Value::Null, &json!("binary"))
    );
    let current = format!("\"{}\"", asset.body["sha256"].as_str().unwrap());
    let body = json!({"content": "bell\u{7}"}).to_string().into_bytes();
    let refused = send(&router, "PUT", &path, admin, Some(&current), body).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{}", refused.body);
}

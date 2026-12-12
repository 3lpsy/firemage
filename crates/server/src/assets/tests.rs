use crate::{App, router};
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
#[cfg(not(feature = "packaged"))]
use sha2::Digest;
use tower::ServiceExt;

#[tokio::test]
async fn spa_assets_keep_api_paths_reserved_and_reject_symlink_escape() {
    let directory = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("index.html"), "<html>firemage</html>").unwrap();
    std::fs::write(directory.path().join("app.wasm"), [0, 97, 115, 109]).unwrap();
    std::fs::create_dir_all(directory.path().join("assets")).unwrap();
    std::fs::write(
        directory.path().join("assets/theme.css"),
        "body { color: #fff; }",
    )
    .unwrap();
    std::fs::write(outside.path().join("secret"), "secret").unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("secret"),
        directory.path().join("secret.txt"),
    )
    .unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let config = firemage_config::Server {
        webui_dir: Some(directory.path().into()),
        ..Default::default()
    };
    let router = router(App::new(firemage_runtime::Runtime::new(db, config)).unwrap());
    for path in [
        "/",
        "/vms/123",
        "/vms/demo/overview",
        "/credentials/keys",
        "/networks",
    ] {
        let response = router
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    }
    let asset_response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/assets/theme.css")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(asset_response.status(), StatusCode::OK);
    assert_eq!(
        asset_response.headers()[header::CONTENT_TYPE],
        "text/css; charset=utf-8"
    );
    for path in [
        "/v1",
        "/v1/missing",
        "/api",
        "/api/missing",
        "/assets/missing.css",
        "/missing.js",
        "/secret.txt",
    ] {
        let response = router
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        assert!(
            response.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("application/json")
        );
    }
    let ws_response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/vms/demo/overview")
                .header(header::UPGRADE, "websocket")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ws_response.status(), StatusCode::NOT_FOUND);
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/%2e%2e/secret")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let response = router
        .oneshot(
            Request::builder()
                .method("HEAD")
                .uri("/app.wasm")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/wasm");
    assert!(to_bytes(response.into_body(), 10).await.unwrap().is_empty());
}

// A test build embeds the UI when `dist/webui` holds one (`just cargo-ui-build`), so a missing or unpinned RUM SDK
// fails here; without it nothing is embedded to check.
#[cfg(not(feature = "packaged"))]
#[tokio::test]
async fn the_embedded_ui_serves_the_pinned_rum_sdk_as_a_script() {
    if super::serving::EMBEDDED.is_empty() {
        return;
    }
    let pin = include_str!("../../../../webui/provider-rum/rum-sdk.toml")
        .lines()
        .find_map(|line| line.strip_prefix("bundle_sha256 = \"")?.strip_suffix('"'))
        .unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let app = App::new(firemage_runtime::Runtime::new(db, Default::default())).unwrap();
    let response = router(app)
        .oneshot(
            Request::builder()
                .uri("/assets/vendor/openobserve-rum.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/javascript; charset=utf-8"
    );
    let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    assert_eq!(format!("{:x}", sha2::Sha256::digest(&body)), pin);
}

// Reloads revalidate: a matching entity tag answers 304 without the body, and changed
// content gets a new tag.
#[tokio::test]
async fn assets_carry_entity_tags_and_answer_revalidation_without_a_body() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("index.html"), "<html>one</html>").unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let config = firemage_config::Server {
        webui_dir: Some(directory.path().into()),
        ..Default::default()
    };
    let router = router(App::new(firemage_runtime::Runtime::new(db, config)).unwrap());
    let get = |tag: Option<&str>| {
        let mut request = Request::builder().uri("/");
        if let Some(tag) = tag {
            request = request.header(header::IF_NONE_MATCH, tag);
        }
        router.clone().oneshot(request.body(Body::empty()).unwrap())
    };
    let first = get(None).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let tag = first.headers()[header::ETAG].to_str().unwrap().to_owned();
    let cached = get(Some(tag.as_str())).await.unwrap();
    assert_eq!(cached.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(cached.headers()[header::ETAG], tag.as_str());
    assert!(to_bytes(cached.into_body(), 10).await.unwrap().is_empty());
    std::fs::write(directory.path().join("index.html"), "<html>two</html>").unwrap();
    let changed = get(Some(tag.as_str())).await.unwrap();
    assert_eq!(changed.status(), StatusCode::OK);
    assert_ne!(changed.headers()[header::ETAG], tag.as_str());
    assert_eq!(
        to_bytes(changed.into_body(), 100).await.unwrap().as_ref(),
        b"<html>two</html>"
    );
}

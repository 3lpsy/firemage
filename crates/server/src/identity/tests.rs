use crate::{App, router};
use axum::{
    body::{Body, Bytes, to_bytes},
    http::{Request, StatusCode},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tower::ServiceExt;

async fn fixture() -> (tempfile::TempDir, axum::Router, String, String) {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let mut tokens = Vec::new();
    for (name, admin) in [("owner", true), ("viewer", false)] {
        let user = firemage_queries::add_user(&db, name.into(), None, admin, None)
            .await
            .unwrap();
        let token = firemage_auth::new_token("api");
        firemage_queries::insert_credential(
            &db,
            &user.id,
            firemage_auth::token_hash(&token),
            "api",
            "test",
            firemage_queries::now() + 60,
        )
        .await
        .unwrap();
        tokens.push(token);
    }
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        asset_dir: Some(directory.path().join("assets")),
        kernel_dir: Some(directory.path().join("kernels")),
        ..Default::default()
    };
    let app = App::new(firemage_runtime::Runtime::new(db, config)).unwrap();
    (directory, router(app), tokens.remove(0), tokens.remove(0))
}

#[tokio::test]
async fn privileged_asset_endpoints_reject_before_polling_request_bodies() {
    let (_directory, router, _owner, viewer) = fixture().await;
    let id = "00000000-0000-4000-8000-000000000001";
    for (method, path) in [
        ("POST", "/v1/assets?alias=test&filename=test.txt".into()),
        ("PUT", format!("/v1/assets/{id}/content?filename=test.txt")),
        ("POST", "/v1/assets/import".into()),
        ("POST", "/v1/assets/git".into()),
        ("PUT", format!("/v1/assets/{id}/source")),
        ("PUT", format!("/v1/assets/{id}/import")),
        ("PUT", format!("/v1/assets/{id}")),
        ("PUT", format!("/v1/assets/{id}/text")),
        ("PUT", "/v1/kernels/test/content?alias=test".into()),
    ] {
        for (token, expected) in [
            (None, StatusCode::UNAUTHORIZED),
            (Some(viewer.as_str()), StatusCode::FORBIDDEN),
        ] {
            let polled = Arc::new(AtomicBool::new(false));
            let observed = polled.clone();
            let body = Body::from_stream(futures_util::stream::once(async move {
                observed.store(true, Ordering::SeqCst);
                Err::<Bytes, _>(std::io::Error::other("unauthorized body was consumed"))
            }));
            let mut request = Request::builder()
                .method(method)
                .uri(&path)
                .header("content-type", "application/json");
            if let Some(token) = token {
                request = request.header("authorization", format!("Bearer {token}"));
            }
            let response = router
                .clone()
                .oneshot(request.body(body).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), expected, "{method} {path}");
            assert!(!polled.load(Ordering::SeqCst), "{method} {path}");
        }
    }
}

#[tokio::test]
async fn early_admin_authorization_keeps_owned_upload_and_read_boundaries() {
    let (_directory, router, owner, viewer) = fixture().await;
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/assets?alias=test&filename=test.txt")
                .header("authorization", format!("Bearer {owner}"))
                .body(Body::from("asset content"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let asset: firemage_wire::FileAsset =
        serde_json::from_slice(&to_bytes(response.into_body(), 8192).await.unwrap()).unwrap();
    for (token, path, expected) in [
        (
            &owner,
            format!("/v1/assets/{}/content", asset.id),
            StatusCode::OK,
        ),
        (
            &viewer,
            format!("/v1/assets/{}/content", asset.id),
            StatusCode::NOT_FOUND,
        ),
        (
            &viewer,
            format!("/v1/assets/{}/source", asset.id),
            StatusCode::NOT_FOUND,
        ),
        (&viewer, "/v1/assets/limits".into(), StatusCode::OK),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(&path)
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{path}");
    }
}

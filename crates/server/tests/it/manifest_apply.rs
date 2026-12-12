use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use firemage_wire::FileAssetUpload;
use serde_json::{Value, json};
use tower::ServiceExt;

async fn request(router: &Router, token: Option<&str>, body: Value) -> (StatusCode, Value) {
    post(router, "/v1/manifests/apply", token, body).await
}
pub(crate) async fn post(
    router: &Router,
    uri: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json");
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}
async fn login(router: &Router, name: &str) -> String {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"username": name, "password": "test-password-123"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    serde_json::from_slice::<Value>(&bytes).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// An administrator with the secret, asset and catalog kernel the document references, a
/// reader, and a second administrator with an empty library. Tokens in that order.
pub(crate) async fn fixture() -> (tempfile::TempDir, Router, Vec<String>) {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let hash = firemage_auth::hash_password("test-password-123").unwrap();
    let mut users = Vec::new();
    for (name, admin) in [("admin", true), ("reader", false), ("other", true)] {
        users.push(
            firemage_queries::add_user(&db, name.into(), Some(hash.clone()), admin, None)
                .await
                .unwrap(),
        );
    }
    let runtime = firemage_runtime::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.path().into()),
            asset_dir: Some(dir.path().join("files")),
            kernel_dir: Some(dir.path().join("kernels")),
            ..Default::default()
        },
    );
    std::fs::create_dir_all(runtime.config.kernel_dir()).unwrap();
    std::fs::write(runtime.config.kernel_dir().join("vmlinux-test"), b"kernel").unwrap();
    runtime
        .assets()
        .upload_file_asset(
            &users[0].id,
            FileAssetUpload {
                alias: "source".into(),
                filename: "source.tar.gz".into(),
            },
            b"archive".to_vec(),
        )
        .await
        .unwrap();
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&users[0].id, "token", "value")
        .await
        .unwrap();
    let router = firemage_server::router(firemage_server::App::new(runtime).unwrap());
    let mut tokens = Vec::new();
    for name in ["admin", "reader", "other"] {
        tokens.push(login(&router, name).await);
    }
    (dir, router, tokens)
}
fn document() -> Value {
    json!({
        "version": 1,
        "kernels": [{"name": "vmlinux-test", "alias": "linux"}],
        "assets": [{"alias": "source"}],
        "secrets": ["token"],
        "networks": [{
            "name": "ci", "subnet": "10.77.1.0/29", "gateway": "10.77.1.1",
            "policy": {"mode": "firemage-only"}
        }],
        "upstream_proxies": [{"alias": "corp", "proxy": {"url": "http://proxy.internal:3128"}}],
        "egress": [{"alias": "github", "policy": {"http": {"rules": [{"host": "api.example.com", "connection": {"route": {"mode": "proxy", "proxy": "corp"}}}]}}}],
        "vms": [{
            "outputs": [{"path": "firemage/output/result"}],
            "config": {
                "version": 1, "kernel_alias": "linux", "egress_policy_alias": "github",
                "attachments": [{"alias": "source", "destination": "/opt/source.tar.gz"}],
                "vm": {
                    "name": "build", "kind": "job",
                    "environment": {"TOKEN": {"secret": "token"}},
                    "network": {"network": "ci", "address": "10.77.1.2", "mac": "02:00:00:00:00:02"}
                }
            }
        }]
    })
}
fn body(edit: impl FnOnce(&mut Value)) -> Value {
    let mut document = document();
    edit(&mut document);
    json!({"document": document, "start": []})
}

#[tokio::test]
async fn manifest_apply_gates_on_admin_and_checks_references_before_touching_state() {
    let (_dir, router, tokens) = fixture().await;
    let admin = Some(tokens[0].as_str());
    assert_eq!(
        request(&router, None, body(|_| {})).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(&router, Some(&tokens[1]), body(|_| {})).await.0,
        StatusCode::FORBIDDEN
    );
    let (status, value) = request(
        &router,
        admin,
        body(|d| d["kernels"][0]["file"] = "kernels/vmlinux".into()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
    assert!(value["error"].as_str().unwrap().contains("file"));
    let (status, value) = request(
        &router,
        admin,
        body(|d| d["secrets"] = json!(["token", "nope"])),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
    assert!(value["error"].as_str().unwrap().contains("nope"));
    assert_eq!(value["applied"]["kernels"], json!([]));
    let (status, value) = request(
        &router,
        admin,
        json!({"document": document(), "start": ["nope"]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
    // Every new name that breaks the alias rule is listed before any section is written.
    let (status, value) = request(
        &router,
        admin,
        body(|d| {
            d["networks"][0]["name"] = "ci_net".into();
            d["vms"][0]["config"]["vm"]["network"]["network"] = "ci_net".into();
            d["vms"][0]["config"]["vm"]["name"] = "build_runner".into();
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
    let error = value["error"].as_str().unwrap();
    assert!(
        error.ends_with(r#"rename network "ci_net", VM "build_runner""#),
        "{error}"
    );
    assert_eq!(value["applied"]["kernels"], json!([]));
    // The other administrator has neither the secret nor the asset in their library.
    let (status, value) = request(&router, Some(&tokens[2]), body(|_| {})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
    assert_eq!(value["applied"]["vms"], json!([]));
}

#[tokio::test]
async fn manifest_apply_converges_and_reports_what_landed_on_failure() {
    let (_dir, router, tokens) = fixture().await;
    let admin = Some(tokens[0].as_str());
    let (status, first) = request(&router, admin, body(|_| {})).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["kernels"][0]["action"], "updated");
    assert_eq!(first["assets"][0]["action"], "unchanged");
    for section in ["networks", "upstream_proxies", "egress", "vms"] {
        assert_eq!(first[section][0]["action"], "created", "{section}");
    }
    assert!(first["vms"][0]["id"].is_string());
    let (status, second) = request(&router, admin, body(|_| {})).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    for section in [
        "kernels",
        "assets",
        "networks",
        "upstream_proxies",
        "egress",
        "vms",
    ] {
        assert_eq!(second[section][0]["action"], "unchanged", "{section}");
    }
    assert!(second["vms"][0].get("fields").is_none(), "{second}");
    assert_eq!(second["vms"][0]["id"], first["vms"][0]["id"]);
    assert_eq!(second["egress"][0]["id"], first["egress"][0]["id"]);
    // A referenced network cannot change definition; the failure names it and keeps the
    // sections applied before it.
    let (status, failure) = request(
        &router,
        admin,
        body(|d| d["networks"][0]["gateway"] = "10.77.1.3".into()),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{failure}");
    assert_eq!(
        failure["failed"],
        json!({"section": "networks", "key": "ci"})
    );
    assert_eq!(failure["applied"]["kernels"][0]["key"], "vmlinux-test");
    assert_eq!(failure["applied"]["networks"], json!([]));
    assert!(failure["error"].as_str().unwrap().contains("referenced"));
}

#[tokio::test]
async fn overlapping_manifest_applies_converge_on_one_vm() {
    let (_dir, router, tokens) = fixture().await;
    let admin = Some(tokens[0].as_str());
    let (left, right) = tokio::join!(
        request(&router, admin, body(|_| {})),
        request(&router, admin, body(|_| {}))
    );
    assert_eq!(left.0, StatusCode::OK, "{}", left.1);
    assert_eq!(right.0, StatusCode::OK, "{}", right.1);
    assert_eq!(left.1["vms"][0]["id"], right.1["vms"][0]["id"]);
    let mut actions = [&left.1, &right.1].map(|applied| applied["vms"][0]["action"].clone());
    actions.sort_by_key(|action| action.to_string());
    assert_eq!(actions, [json!("created"), json!("unchanged")]);
}

#[tokio::test]
async fn manifest_preflight_counts_pending_uploads_and_refuses_other_names() {
    let (_dir, router, tokens) = fixture().await;
    let uri = "/v1/manifests/preflight";
    let mut fresh = document();
    fresh["secrets"] = json!(["token", "fresh"]);
    let input = json!({"document": fresh.clone(), "pending": {"secrets": ["fresh"]}});
    let (status, value) = post(&router, uri, Some(&tokens[1]), input.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{value}");
    let (status, value) = post(&router, uri, Some(&tokens[0]), input).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{value}");
    let without = json!({"document": fresh, "pending": {}});
    let (status, value) = post(&router, uri, Some(&tokens[0]), without).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
    // A pending name the document does not reference cannot waive anything.
    let stray = json!({"document": document(), "pending": {"secrets": ["fresh"]}});
    let (status, value) = post(&router, uri, Some(&tokens[0]), stray).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
}

#[tokio::test]
async fn manifest_apply_refuses_bodies_over_the_router_limit() {
    let (_dir, router, tokens) = fixture().await;
    let padded = body(|d| d["assets"][0]["filename"] = "x".repeat(9 * 1024 * 1024).into());
    let (status, _) = request(&router, Some(&tokens[0]), padded).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
}

//! VM Logs through the router: events reach the VM's log, reads follow VM visibility, clear
//! is an administrator's and logs itself, and a stopped or deleted VM behaves.
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use firemage_vm_log_layer::{VmLogLayer, VmScopeFilter};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;
use tracing_subscriber::{Layer, layer::SubscriberExt};

struct Fixture {
    router: Router,
    runtime: firemage_runtime::Runtime,
    _directory: tempfile::TempDir,
}

impl Fixture {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let hash = firemage_auth::hash_password("test-password-123").unwrap();
        for (name, admin) in [("alice", true), ("owner", false), ("other", false)] {
            firemage_queries::add_user(&db, name.into(), Some(hash.clone()), admin, None)
                .await
                .unwrap();
        }
        let config = firemage_config::Server {
            data_dir: Some(directory.path().into()),
            asset_dir: Some(directory.path().join("assets")),
            kernel_dir: Some(directory.path().join("kernels")),
            ..Default::default()
        };
        let runtime = firemage_runtime::Runtime::new(db, config);
        Self {
            router: firemage_server::router(firemage_server::App::new(runtime.clone()).unwrap()),
            runtime,
            _directory: directory,
        }
    }

    async fn request(&self, method: &str, path: &str, token: &str) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from(if method == "GET" { "" } else { "{}" }))
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn login(&self, name: &str) -> String {
        let request = Request::builder()
            .method("POST")
            .uri("/v1/auth/login")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"username":name,"password":"test-password-123"}).to_string(),
            ))
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()["token"]
            .as_str()
            .unwrap()
            .into()
    }
}

fn messages(page: &Value) -> Vec<String> {
    page["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["message"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn vm_logs_follow_visibility_and_clear_is_logged() {
    let f = Fixture::new().await;
    // This test's thread routes into this runtime's store only; nothing global is attached.
    let _routing = tracing::subscriber::set_default(tracing_subscriber::registry().with(
        VmLogLayer::with_sink(Arc::new(f.runtime.vm_logs().clone())).with_filter(VmScopeFilter),
    ));
    let alice = f.login("alice").await;
    let owner_token = f.login("owner").await;
    let other = f.login("other").await;
    let (_, me) = f.request("GET", "/v1/me", &owner_token).await;
    let vm = f
        .runtime
        .define(
            me["id"].as_str().unwrap(),
            serde_json::from_value(json!({"name":"logged","kind":"persistent",
                "rootfs":{"kind":"oci","image":"example/runner:stable","connection":{"route":{"mode":"direct"}}}}))
            .unwrap(),
        )
        .await
        .unwrap();
    let base = format!("/v1/vms/{}/vm-logs", vm.id);

    // A defined, never-started VM reads normally; successful reads stay out of its log.
    let (status, page) = f.request("GET", &base, &owner_token).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(messages(&page), vec!["vm defined"]);
    let (_, page) = f.request("GET", &base, &owner_token).await;
    assert_eq!(messages(&page), vec!["vm defined"]);

    // Another user cannot see it, and no visitor may clear it but an administrator.
    let (status, _) = f.request("GET", &base, &other).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = f.request("GET", &format!("{base}/stream"), &other).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = f
        .request("POST", &format!("{base}/clear"), &owner_token)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for bad in ["level=trace", "source=kernel", "limit=0", "colour=red"] {
        let (status, _) = f
            .request("GET", &format!("{base}?{bad}"), &owner_token)
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }

    // The clear and the request that made it are the emptied log's first records.
    let (status, cleared) = f.request("POST", &format!("{base}/clear"), &alice).await;
    assert_eq!(status, StatusCode::OK, "{cleared}");
    assert!(cleared["removed"].as_u64().unwrap() > 0);
    let (_, page) = f
        .request("GET", &format!("{base}?order=asc"), &owner_token)
        .await;
    assert_eq!(
        messages(&page),
        vec!["vm log cleared", "activity recorded", "request"]
    );
    let request = &page["records"][2];
    assert_eq!(request["source"], "api");
    assert_eq!(request["fields"]["route"], "/v1/vms/{id}/vm-logs/clear");
    let (_, summary) = f
        .request("GET", &format!("{base}/summary?level=error"), &owner_token)
        .await;
    assert_eq!(
        (
            summary["total"].as_u64(),
            summary["by_level"]["info"].as_u64()
        ),
        (Some(0), Some(2))
    );

    // Deleting the VM deletes its log, and the delete's own request line does not revive it.
    let (status, _) = f
        .request("DELETE", &format!("/v1/vms/{}", vm.id), &alice)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!f.runtime.vm_logs().root().join(&vm.id).exists());
}

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[path = "network_monitor/export.rs"]
mod export;

struct Fixture {
    router: Router,
    runtime: firemage_runtime::Runtime,
    _directory: tempfile::TempDir,
    statements: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}
impl Fixture {
    async fn new() -> Self {
        let directory = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let mut db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let hash = firemage_auth::hash_password("test-password-123").unwrap();
        for (name, admin) in [("alice", true), ("reader", false), ("other", false)] {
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
        let statements = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = statements.clone();
        db.set_metric_callback(move |info| {
            recorded.lock().unwrap().push(info.statement.sql.clone())
        });
        let runtime = firemage_runtime::Runtime::new(db, config);
        Self {
            router: firemage_server::router(firemage_server::App::new(runtime.clone()).unwrap()),
            runtime,
            _directory: directory,
            statements,
        }
    }
    async fn request(
        &self,
        method: &str,
        path: &str,
        token: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"));
        let response = self
            .router
            .clone()
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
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
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        body["token"].as_str().unwrap().into()
    }
}

#[tokio::test]
async fn network_routes_are_owner_scoped_validated_and_clears_are_admin_only() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let reader = f.login("reader").await;
    let other = f.login("other").await;
    let (_, me) = f.request("GET", "/v1/me", &reader, Value::Null).await;
    let owner = me["id"].as_str().unwrap().to_owned();
    f.runtime
        .create_network(
            &owner,
            serde_json::from_value(json!({"name":"net","subnet":"172.30.0.0/24","gateway":"172.30.0.1","policy":{"mode":"isolated"}})).unwrap(),
        )
        .await
        .unwrap();
    let vm = f
        .runtime
        .define(
            &owner,
            serde_json::from_value(json!({"name":"mon","kind":"persistent","rootfs":{"kind":"oci","image":"example/runner:stable","connection":{"route":{"mode":"direct"}}},
                "network":{"network":"net","address":"172.30.0.2","mac":"02:00:00:00:00:02"},"monitoring":{"network":true}})).unwrap(),
        )
        .await
        .unwrap();
    assert!(vm.spec.monitoring.network);
    let base = format!("/v1/vms/{}/network", vm.id);
    let event = firemage_queries::event_row(
        &owner,
        &vm.id,
        None,
        &firemage_wire::NetworkEvent {
            id: 0,
            at: 1000,
            run: None,
            kind: firemage_wire::NetworkEventKind::Http,
            proto: None,
            src: None,
            src_port: None,
            dst: None,
            dst_port: Some(443),
            host: Some("api.example.com".into()),
            method: Some("GET".into()),
            path: Some("/x?token".into()),
            status: Some(200),
            rule: None,
            verdict: firemage_wire::Verdict::Allowed,
            reason: None,
            bytes_in: 5,
            bytes_out: 1,
            duration_ms: Some(3),
            headers: Some([("authorization".to_owned(), "<redacted>".to_owned())].into()),
            detail: None,
        },
    )
    .unwrap();
    firemage_queries::insert_events(&f.runtime.db, vec![event])
        .await
        .unwrap();
    for (protocol, total) in [("http", 1), ("websocket", 0)] {
        let (status, list) = f
            .request(
                "GET",
                &format!("{base}?protocol={protocol}"),
                &reader,
                Value::Null,
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list["total"], total);
    }
    let (invalid, _) = f
        .request("GET", &format!("{base}?protocol=ftp"), &reader, Value::Null)
        .await;
    assert_eq!(invalid, StatusCode::BAD_REQUEST);
    for token in [&reader, &alice] {
        let (status, list) = f.request("GET", &base, token, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{list}");
        assert_eq!(list["total"], 1);
        assert_eq!(list["events"][0]["headers"]["authorization"], "<redacted>");
        let (status, summary) = f
            .request("GET", &format!("{base}/summary"), token, Value::Null)
            .await;
        assert_eq!(status, StatusCode::OK, "{summary}");
        assert_eq!(summary["policy"], "isolated");
        assert_eq!(summary["enabled"], true);
        assert_eq!(summary["rows"], 1);
    }
    let (status, _) = f.request("GET", &base, &other, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "foreign non-admin");
    for query in [
        "?run=../x",
        "?limit=5000",
        "?kind=bogus",
        "?run=01234567-89ab-cdef-0123-456789abcdef",
    ] {
        let (status, body) = f
            .request("GET", &format!("{base}{query}"), &reader, Value::Null)
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
    }
    let (status, _) = f
        .request("GET", &format!("{base}/pcap"), &reader, Value::Null)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "no pcap file");
    let (status, _) = f
        .request("GET", &format!("{base}/export"), &reader, Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    // Clear: admin only (the owner and a foreign non-admin both get 403); recorded.
    for user in [&reader, &other] {
        let (status, _) = f
            .request("POST", &format!("{base}/clear"), user, json!({}))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "non-admin clear");
    }
    let (status, _) = f
        .request(
            "POST",
            &format!("{base}/clear"),
            &alice,
            json!({"run":"../x"}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = f
        .request("POST", &format!("{base}/clear"), &alice, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "admin clears: {body}");
    assert_eq!(body["deleted"], 1);
    let (status, _) = f
        .request("POST", "/v1/network-events/clear", &reader, json!({}))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = f
        .request("POST", "/v1/network-events/clear", &alice, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, activity) = f.request("GET", "/v1/activity", &alice, Value::Null).await;
    let clears = activity
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["action"] == "network.clear")
        .count();
    assert_eq!(clears, 2);
    // Traffic: a non-admin only sees their own VMs; a bad window is rejected.
    let (status, traffic) = f
        .request(
            "GET",
            "/v1/networks/net/traffic?since=0&until=5000",
            &reader,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{traffic}");
    assert_eq!(traffic["vms"][0]["id"], vm.id);
    let (status, _) = f
        .request("GET", "/v1/networks/net/traffic", &other, Value::Null)
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "another owner's network is not visible"
    );
    let (status, _) = f
        .request(
            "GET",
            "/v1/networks/net/traffic?since=10&until=5",
            &reader,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn network_export_fails_if_a_later_page_cannot_be_read() {
    let f = Fixture::new().await;
    let token = f.login("reader").await;
    let owner = firemage_queries::user_by_name(&f.runtime.db, "reader")
        .await
        .unwrap()
        .unwrap();
    let vm = firemage_queries::insert_vm(
        &f.runtime.db,
        &owner.id,
        "export",
        json!({"name":"export", "kind":"persistent"}).to_string(),
        "/tmp/export.sock".into(),
    )
    .await
    .unwrap();
    let event = serde_json::from_value(json!({
        "id":0, "at":1000, "kind":"http", "verdict":"allowed", "bytes_in":0, "bytes_out":0,
    }))
    .unwrap();
    let event = firemage_queries::event_row(&owner.id, &vm.id, None, &event).unwrap();
    firemage_queries::insert_events(&f.runtime.db, vec![event; 1001])
        .await
        .unwrap();
    let request = Request::builder()
        .uri(format!("/v1/vms/{}/network/export", vm.id))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = f.router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    // The response has read its first page; break the database before the stream reads the next.
    f.runtime.db.clone().close().await.unwrap();
    assert!(to_bytes(response.into_body(), 1024 * 1024).await.is_err());
}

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
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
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
struct Fixture {
    _directory: tempfile::TempDir,
    router: Router,
}
async fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    for (name, admin) in [("admin", true), ("other", true), ("reader", false)] {
        let owner = firemage_queries::add_user(&db, name.into(), None, admin, None)
            .await
            .unwrap();
        firemage_queries::insert_credential(
            &db,
            &owner.id,
            firemage_auth::token_hash(name),
            "session",
            "test",
            firemage_queries::now() + 600,
        )
        .await
        .unwrap();
    }
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        service_map_policy: Some(serde_json::from_value(json!({
            "enabled": true,
            "worker_uid": 65534, "worker_gid": 65534,
            "grants": [{"addresses":["127.0.0.1/32"], "ports":[{"first":20000,"last":30000}], "modes":["tcp","http"]}]
        })).unwrap()),
        ..Default::default()
    };
    let router = firemage_server::router(
        firemage_server::App::new(firemage_runtime::Runtime::new(db.clone(), config)).unwrap(),
    );
    Fixture {
        _directory: directory,
        router,
    }
}

fn definition(alias: &str) -> Value {
    json!({"alias":alias, "listener":{"mode":"tcp", "bind":{"address":"127.0.0.1", "port":23456}}, "routes":[{"name":"ssh", "guest_port":22}]})
}

#[tokio::test]
async fn service_catalog_enforces_owner_grants_and_revisions() {
    let f = fixture().await;
    assert_eq!(
        request(&f.router, "GET", "/v1/service-maps", None, Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let input = json!({"definition":definition("shell")});
    assert_eq!(
        request(
            &f.router,
            "POST",
            "/v1/service-maps",
            Some("reader"),
            input.clone()
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, map) = request(&f.router, "POST", "/v1/service-maps", Some("admin"), input).await;
    assert_eq!(status, StatusCode::OK, "{map}");
    let id = map["id"].as_str().unwrap();
    let path = format!("/v1/service-maps/{id}");
    for suffix in ["", "/status", "/events", "/events/export"] {
        assert_eq!(
            request(
                &f.router,
                "GET",
                &format!("{path}{suffix}"),
                Some("other"),
                Value::Null
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
    }
    let (_, maps) = request(
        &f.router,
        "GET",
        "/v1/service-maps",
        Some("other"),
        Value::Null,
    )
    .await;
    assert!(maps.as_array().unwrap().is_empty());
    let mut update = json!({"definition":map["definition"], "revision":map["revision"]});
    update["definition"]["routes"][0]["guest_port"] = json!(2222);
    let (status, updated) = request(&f.router, "PUT", &path, Some("admin"), update.clone()).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert!(
        !request(&f.router, "PUT", &path, Some("admin"), update)
            .await
            .0
            .is_success()
    );
    let mut blocked = definition("public");
    blocked["listener"]["bind"]["address"] = json!("0.0.0.0");
    assert!(
        !request(
            &f.router,
            "POST",
            "/v1/service-maps",
            Some("admin"),
            json!({"definition":blocked})
        )
        .await
        .0
        .is_success()
    );
    let (status, error) = request(
        &f.router,
        "DELETE",
        &format!("{path}?revision={}", updated["revision"]),
        Some("admin"),
        Value::Null,
    )
    .await;
    assert!(status.is_success(), "{error}");
}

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
    db: firemage_queries::DatabaseConnection,
    router: Router,
    owners: Vec<String>,
}
async fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let mut owners = Vec::new();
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
        owners.push(owner.id);
    }
    let config = firemage_config::Server {
        data_dir: Some(directory.path().into()),
        mount_policy: Some(firemage_config::MountHostPolicy {
            allow_remote: true,
            worker_uid: Some(65534),
            worker_gid: Some(65534),
            ..Default::default()
        }),
        ..Default::default()
    };
    let router = firemage_server::router(
        firemage_server::App::new(firemage_runtime::Runtime::new(db.clone(), config)).unwrap(),
    );
    Fixture {
        _directory: directory,
        db,
        router,
        owners,
    }
}
fn mount(name: &str) -> Value {
    json!({"name": name, "source":{"kind":"remote","endpoint_id":name}})
}

#[tokio::test]
async fn mount_catalog_requires_explicit_grants_and_owner_mutations() {
    let f = fixture().await;
    assert_eq!(
        request(&f.router, "GET", "/v1/mounts", None, Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(
            &f.router,
            "POST",
            "/v1/mounts",
            Some("reader"),
            mount("project")
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, created) = request(
        &f.router,
        "POST",
        "/v1/mounts",
        Some("admin"),
        mount("project"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let id = created["id"].as_str().unwrap();
    let path = format!("/v1/mounts/{id}");
    for user in ["other", "reader"] {
        assert_eq!(
            request(&f.router, "GET", &path, Some(user), Value::Null)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            request(&f.router, "GET", "/v1/mounts", Some(user), Value::Null)
                .await
                .1,
            json!([])
        );
    }
    assert_eq!(
        request(
            &f.router,
            "PUT",
            &format!("{path}/grants"),
            Some("admin"),
            json!({"user_id":f.owners[2]})
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(&f.router, "GET", &path, Some("reader"), Value::Null)
            .await
            .0,
        StatusCode::OK
    );
    let owner_view = request(&f.router, "GET", &path, Some("admin"), Value::Null)
        .await
        .1;
    assert_eq!(owner_view["grants"][0]["user_id"], f.owners[2]);
    assert_eq!(owner_view["can_write"], true);
    let shared_view = request(&f.router, "GET", &path, Some("reader"), Value::Null)
        .await
        .1;
    assert_eq!(shared_view["grants"], json!([]));
    assert_eq!(shared_view["can_write"], false);
    assert!(
        firemage_queries::mount_for_use(&f.db, &f.owners[2], id, true)
            .await
            .is_err()
    );
    assert_eq!(
        request(&f.router, "DELETE", &path, Some("other"), Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(
            &f.router,
            "DELETE",
            &format!("{path}/grants/{}", f.owners[2]),
            Some("admin"),
            Value::Null
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(&f.router, "GET", &path, Some("reader"), Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let mut update = mount("project");
    update["name"] = json!("renamed");
    update["revision"] = json!(1);
    assert_eq!(
        request(&f.router, "PUT", &path, Some("admin"), update.clone())
            .await
            .0,
        StatusCode::OK
    );
    assert!(
        !request(&f.router, "PUT", &path, Some("admin"), update)
            .await
            .0
            .is_success()
    );
    assert_eq!(
        request(&f.router, "DELETE", &path, Some("admin"), Value::Null)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn credential_providers_keep_secret_values_and_metadata_authority_private() {
    let f = fixture().await;
    for name in ["access", "secret"] {
        assert_eq!(
            request(
                &f.router,
                "PUT",
                &format!("/v1/secrets/{name}"),
                Some("admin"),
                json!({"value":"private-credential-value"})
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    let input = json!({"name":"storage","source":{"kind":"stored-aws","access_key_secret":"access","secret_key_secret":"secret"}});
    assert!(
        !request(
            &f.router,
            "POST",
            "/v1/credential-providers",
            Some("other"),
            input.clone()
        )
        .await
        .0
        .is_success()
    );
    let (status, provider) = request(
        &f.router,
        "POST",
        "/v1/credential-providers",
        Some("admin"),
        input,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{provider}");
    assert!(!provider.to_string().contains("private-credential-value"));
    let path = format!(
        "/v1/credential-providers/{}",
        provider["id"].as_str().unwrap()
    );
    assert_eq!(
        request(&f.router, "GET", &path, Some("other"), Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let metadata =
        json!({"name":"instance","source":{"kind":"ec2-imds-v2","profile":"unauthorized"}});
    assert!(
        !request(
            &f.router,
            "POST",
            "/v1/credential-providers",
            Some("admin"),
            metadata
        )
        .await
        .0
        .is_success()
    );
}

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

pub(crate) struct Fixture {
    router: Router,
    pub(crate) runtime: firemage_runtime::Runtime,
    _directory: tempfile::TempDir,
}
impl Fixture {
    pub(crate) async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let hash = firemage_auth::hash_password("test-password-123").unwrap();
        for (name, admin) in [("alice", true), ("bob", true), ("reader", false)] {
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
    pub(crate) async fn request(
        &self,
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
            if bytes.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&bytes).unwrap()
            },
        )
    }
    pub(crate) async fn login(&self, name: &str) -> String {
        let (status, body) = self
            .request(
                "POST",
                "/v1/auth/login",
                None,
                json!({"username":name,"password":"test-password-123"}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["token"].as_str().unwrap().into()
    }
}

#[tokio::test]
async fn login_rotation_and_revocation() {
    let f = Fixture::new().await;
    assert_eq!(
        f.request("GET", "/v1/me", None, Value::Null).await.0,
        StatusCode::UNAUTHORIZED
    );
    for name in ["alice", "missing"] {
        let (status, body) = f
            .request(
                "POST",
                "/v1/auth/login",
                None,
                json!({"username":name,"password":"wrong"}),
            )
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"], "invalid username or password");
    }
    let token = f.login("alice").await;
    let (left, right) = tokio::join!(
        f.request("POST", "/v1/auth/refresh", Some(&token), Value::Null),
        f.request("POST", "/v1/auth/refresh", Some(&token), Value::Null)
    );
    assert_ne!(left.0.is_success(), right.0.is_success());
    let winner = if left.0.is_success() { left.1 } else { right.1 };
    let new_token = winner["token"].as_str().unwrap();
    assert_ne!(token, new_token);
    assert_eq!(
        f.request("GET", "/v1/me", Some(&token), Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        f.request("GET", "/v1/me", Some(new_token), Value::Null)
            .await
            .1["username"],
        "alice"
    );
    assert_eq!(
        f.request("POST", "/v1/auth/logout", Some(new_token), Value::Null)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        f.request("GET", "/v1/me", Some(new_token), Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn api_tokens_are_expiring_owned_and_act_as_their_user() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let bob = f.login("bob").await;
    let input = json!({"name":"runner","expires_at":firemage_queries::now() + 3600});
    assert_eq!(
        f.request(
            "POST",
            "/v1/apitokens",
            Some(&alice),
            json!({"name":"expired","expires_at":1})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    // A session cannot mint a token past the server's maximum lifetime (default 365 days).
    let (status, result) = f
        .request(
            "POST",
            "/v1/apitokens",
            Some(&alice),
            json!({"name":"forever","expires_at":firemage_queries::now() + 400 * 86400}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{result}");
    let (status, result) = f
        .request("POST", "/v1/apitokens", Some(&alice), input.clone())
        .await;
    assert_eq!(status, StatusCode::OK);
    let api = result["token"].as_str().unwrap();
    assert_eq!(
        f.request("GET", "/v1/me", Some(api), Value::Null).await.1["username"],
        "alice"
    );
    assert_eq!(
        f.request("POST", "/v1/auth/refresh", Some(api), Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    // A token is its user: it may mint further tokens, owned by that user and no longer-lived.
    assert_eq!(
        f.request("POST", "/v1/apitokens", Some(api), input).await.0,
        StatusCode::OK
    );
    assert_eq!(
        f.request(
            "POST",
            "/v1/apitokens",
            Some(api),
            json!({"name":"forever","expires_at":firemage_queries::now() + 7200})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (_, list) = f
        .request("GET", "/v1/apitokens", Some(&alice), Value::Null)
        .await;
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert!(list[0].get("token").is_none());
    assert!(list[0].get("token_hash").is_none());
    let path = format!("/v1/apitokens/{}", list[0]["id"].as_str().unwrap());
    assert_eq!(
        f.request("GET", "/v1/apitokens", Some(&bob), Value::Null)
            .await
            .1,
        json!([])
    );
    assert_eq!(
        f.request("DELETE", &path, Some(&bob), Value::Null).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        f.request("GET", "/v1/me", Some(api), Value::Null).await.0,
        StatusCode::OK
    );
    assert_eq!(
        f.request("DELETE", &path, Some(&alice), Value::Null)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        f.request("GET", "/v1/me", Some(api), Value::Null).await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn vm_ownership_and_host_permissions_are_enforced() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let bob = f.login("bob").await;
    let reader = f.login("reader").await;
    let spec = json!({"name":"job"});
    assert_eq!(
        f.request("POST", "/v1/vms", Some(&reader), spec.clone())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        f.request("GET", "/v1/users", Some(&reader), Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (status, vm) = f.request("POST", "/v1/vms", Some(&alice), spec).await;
    assert_eq!(status, StatusCode::OK, "{vm}");
    let path = format!("/v1/vms/{}", vm["id"].as_str().unwrap());
    assert_eq!(
        f.request("GET", &path, Some(&alice), Value::Null).await.0,
        StatusCode::OK
    );
    assert_eq!(
        f.request("GET", "/v1/vms", Some(&reader), Value::Null)
            .await
            .1,
        json!([])
    );
    assert_eq!(
        f.request("GET", &path, Some(&bob), Value::Null).await.0,
        StatusCode::OK
    );
    for (method, suffix, body) in [
        ("GET", "", Value::Null),
        ("DELETE", "", Value::Null),
        ("GET", "/logs", Value::Null),
        ("GET", "/files?path=result.txt", Value::Null),
        ("GET", "/directory?inode=2", Value::Null),
        ("GET", "/files/download?inode=12", Value::Null),
        ("POST", "/actions", json!({"action":"stop"})),
        ("POST", "/firecracker", json!({"method":"GET","path":"/"})),
        ("GET", "/runs", Value::Null),
        (
            "GET",
            "/runs/10000000-0000-4000-8000-000000000001",
            Value::Null,
        ),
        (
            "DELETE",
            "/runs/10000000-0000-4000-8000-000000000001",
            Value::Null,
        ),
        (
            "POST",
            "/runs/delete",
            json!({"ids":["10000000-0000-4000-8000-000000000001"]}),
        ),
    ] {
        let (status, body) = f
            .request(method, &format!("{path}{suffix}"), Some(&reader), body)
            .await;
        assert!(status.is_client_error(), "{method} {suffix}: {status}");
        assert!(
            body["error"] == "VM not found"
                || body["error"] == "administrator required for host resource access"
        );
    }
    assert_eq!(
        f.request("GET", &path, Some(&alice), Value::Null).await.1["state"],
        "defined"
    );
}

#[tokio::test]
async fn management_rejects_readers_and_edits_defined_vms() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let reader = f.login("reader").await;
    for path in ["/v1/config", "/v1/users"] {
        assert_eq!(
            f.request("GET", path, Some(&reader), Value::Null).await.0,
            StatusCode::FORBIDDEN
        );
    }
    for (method, path) in [("POST", "/v1/config/validate"), ("PUT", "/v1/config")] {
        assert_eq!(
            f.request(
                method,
                path,
                Some(&reader),
                json!({"toml":"[server]", "revision":"stale"})
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        f.request("GET", "/v1/host", Some(&reader), Value::Null)
            .await
            .0,
        StatusCode::OK
    );
    let (_, vm) = f
        .request("POST", "/v1/vms", Some(&alice), json!({"name":"before"}))
        .await;
    let path = format!("/v1/vms/{}", vm["id"].as_str().unwrap());
    assert_eq!(
        f.request("PUT", &path, Some(&reader), json!({"name":"hijack"}))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (status, vm) = f
        .request(
            "PUT",
            &path,
            Some(&alice),
            json!({"name":"after","vcpus":2}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{vm}");
    assert_eq!(vm["spec"]["name"], "after");
    assert_eq!(vm["spec"]["vcpus"], 2);
    let (_, activity) = f
        .request("GET", "/v1/activity", Some(&alice), Value::Null)
        .await;
    assert!(
        activity
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["action"] == "vm.update")
    );
}

#[tokio::test]
async fn image_cache_routes_are_admin_only_and_prunes_are_recorded() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let reader = f.login("reader").await;
    let usage = "/v1/host/image-cache";
    let prune = "/v1/host/image-cache/prune";
    for (method, path) in [("GET", usage), ("POST", prune)] {
        let (status, body) = f
            .request(method, path, Some(&reader), json!({"all": true}))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    let (status, body) = f.request("GET", usage, Some(&alice), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let max_bytes = 32u64 * 1024 * 1024 * 1024;
    let empty = json!({"max_bytes": max_bytes, "used_bytes": 0, "blobs": 0, "sources": []});
    assert_eq!(body, empty);
    let (status, body) = f
        .request("POST", prune, Some(&alice), json!({"all": true}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let nothing = json!({"removed_blobs": 0, "removed_bytes": 0, "remaining_bytes": 0});
    assert_eq!(body, nothing);
    let (_, activity) = f
        .request("GET", "/v1/activity", Some(&alice), Value::Null)
        .await;
    let recorded: Vec<_> = activity
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["resource"] == "image-cache")
        .map(|event| (event["action"].as_str().unwrap(), event["actor"].as_str()))
        .collect();
    assert_eq!(recorded, [("image-cache.prune", Some("alice"))]);
}

#[tokio::test]
async fn disabling_users_revokes_sessions_and_blocks_login() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let bob = f.login("bob").await;
    let (_, users) = f
        .request("GET", "/v1/users", Some(&alice), Value::Null)
        .await;
    let user = users
        .as_array()
        .unwrap()
        .iter()
        .find(|user| user["username"] == "bob")
        .unwrap();
    let path = format!("/v1/users/{}", user["id"].as_str().unwrap());
    let (status, body) = f
        .request(
            "PUT",
            &path,
            Some(&alice),
            json!({"username":"bob","admin":true,"disabled":true}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        f.request("GET", "/v1/me", Some(&bob), Value::Null).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        f.request(
            "POST",
            "/v1/auth/login",
            None,
            json!({"username":"bob","password":"test-password-123"})
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let user = users
        .as_array()
        .unwrap()
        .iter()
        .find(|user| user["username"] == "alice")
        .unwrap();
    let path = format!("/v1/users/{}", user["id"].as_str().unwrap());
    assert_eq!(
        f.request("DELETE", &path, Some(&alice), Value::Null)
            .await
            .0,
        StatusCode::CONFLICT
    );
}

// With OIDC no longer configured, resending a user's stored subject keeps the link, so
// the user can still be disabled; linking a new subject still needs an issuer.
#[tokio::test]
async fn oidc_linked_users_can_be_disabled_without_oidc_configured() {
    let f = Fixture::new().await;
    let admin = f.login("alice").await;
    let user = firemage_queries::add_user_with_issuer(
        &f.runtime.db,
        "federated".into(),
        None,
        false,
        Some("subject".into()),
        Some("https://identity.example.test".into()),
    )
    .await
    .unwrap();
    let path = format!("/v1/users/{}", user.id);
    let edit = |subject: &str| {
        let mut body = json!({"username":"federated","admin":false,"disabled":true});
        body["oidc_subject"] = json!(subject);
        body
    };
    let (status, body) = f.request("PUT", &path, Some(&admin), edit("other")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, body) = f.request("PUT", &path, Some(&admin), edit("subject")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["disabled"], true);
    assert_eq!(body["oidc_issuer"], "https://identity.example.test");
}

#[tokio::test]
async fn activity_visibility_follows_user_id_when_names_are_reused() {
    let f = Fixture::new().await;
    let admin = f.login("alice").await;
    let reader = f.login("reader").await;
    let created = f
        .request(
            "POST",
            "/v1/apitokens",
            Some(&reader),
            json!({"name":"private-history","expires_at":firemage_queries::now()+600}),
        )
        .await;
    assert_eq!(created.0, StatusCode::OK);
    let rows = f
        .request("GET", "/v1/users", Some(&admin), Value::Null)
        .await
        .1;
    let id = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|user| user["username"] == "reader")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    assert_eq!(
        f.request(
            "PUT",
            &format!("/v1/users/{id}"),
            Some(&admin),
            json!({"username":"renamed-reader","admin":false,"disabled":false})
        )
        .await
        .0,
        StatusCode::OK
    );
    let retained = f
        .request("GET", "/v1/activity", Some(&reader), Value::Null)
        .await
        .1;
    assert!(
        retained
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["resource"] == "private-history")
    );
    assert_eq!(
        f.request(
            "POST",
            "/v1/users",
            Some(&admin),
            json!({"username":"reader","password":"test-password-123"})
        )
        .await
        .0,
        StatusCode::OK
    );
    let replacement = f.login("reader").await;
    let rows = f
        .request("GET", "/v1/activity", Some(&replacement), Value::Null)
        .await
        .1;
    let actions: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, ["auth.login"]);
}

// A bearer login is audited like a browser one, and serial input records one row per
// session and VM rather than one per keystroke.
#[tokio::test]
async fn api_logins_and_the_first_serial_input_are_recorded() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let (status, vm) = f
        .request(
            "POST",
            "/v1/vms",
            Some(&alice),
            json!({"name":"console", "terminal":true}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{vm}");
    let id = vm["id"].as_str().unwrap();
    let path = format!("/v1/vms/{id}/terminal");
    for _ in 0..2 {
        f.request("POST", &path, Some(&alice), json!({"input":"id\n"}))
            .await;
    }
    let (_, activity) = f
        .request("GET", "/v1/activity", Some(&alice), Value::Null)
        .await;
    let mut recorded: Vec<_> = activity
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["action"] == "auth.login" || row["action"] == "vm.serial")
        .map(|row| {
            (
                row["action"].as_str().unwrap(),
                row["resource"].as_str().unwrap(),
            )
        })
        .collect();
    recorded.sort();
    assert_eq!(recorded, [("auth.login", "api"), ("vm.serial", id)]);
}

#[tokio::test]
async fn secrets_are_write_only_owner_scoped_and_token_usable() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let bob = f.login("bob").await;
    let reader = f.login("reader").await;
    let (status, metadata) = f
        .request(
            "PUT",
            "/v1/secrets/service-key",
            Some(&alice),
            json!({"value":"do-not-return"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{metadata}");
    assert_eq!(metadata["name"], "service-key");
    assert!(!metadata.to_string().contains("do-not-return"));
    let (_, list) = f
        .request("GET", "/v1/secrets", Some(&alice), Value::Null)
        .await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert!(!list.to_string().contains("do-not-return"));
    let (_, list) = f
        .request("GET", "/v1/secrets", Some(&bob), Value::Null)
        .await;
    assert!(list.as_array().unwrap().is_empty());
    assert_eq!(
        f.request("DELETE", "/v1/secrets/service-key", Some(&bob), Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        f.request("GET", "/v1/secrets", Some(&reader), Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (_, token) = f
        .request(
            "POST",
            "/v1/apitokens",
            Some(&alice),
            json!({"name":"automation","expires_at":firemage_queries::now()+3600}),
        )
        .await;
    // An administrator API token is that administrator: it sets, lists and deletes secrets.
    assert_eq!(
        f.request(
            "PUT",
            "/v1/secrets/ci-key",
            token["token"].as_str(),
            json!({"value":"from-ci"})
        )
        .await
        .0,
        StatusCode::OK
    );
    let (status, listed) = f
        .request("GET", "/v1/secrets", token["token"].as_str(), Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "ci-key")
    );
    assert_eq!(
        f.request(
            "DELETE",
            "/v1/secrets/ci-key",
            token["token"].as_str(),
            Value::Null
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        f.request("GET", "/v1/secrets/service-key", Some(&alice), Value::Null)
            .await
            .0,
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(
        f.request(
            "DELETE",
            "/v1/secrets/service-key",
            Some(&alice),
            Value::Null
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn terminal_enforces_auth_owner_and_admin_input() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let reader = f.login("reader").await;
    let (status, vm) = f
        .request(
            "POST",
            "/v1/vms",
            Some(&alice),
            json!({"name":"console", "terminal":true}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{vm}");
    let path = format!("/v1/vms/{}/terminal", vm["id"].as_str().unwrap());
    assert_eq!(
        f.request("GET", &path, None, Value::Null).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert!(
        !f.request("GET", &path, Some(&reader), Value::Null)
            .await
            .0
            .is_success()
    );
    assert_eq!(
        f.request("POST", &path, Some(&reader), json!({"input":"id\n"}))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (status, value) = f.request("GET", &path, Some(&alice), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value["state"], "not-running");
    assert!(
        !f.request("POST", &path, Some(&alice), json!({"input":"id\n"}))
            .await
            .0
            .is_success()
    );
    let response = f
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&path)
                .header("cookie", format!("firemage_session={alice}"))
                .header("content-type", "application/json")
                .body(Body::from(json!({"input":"id\n"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn log_streams_keep_legacy_separate_and_resume_by_byte_offset() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let reader = f.login("reader").await;
    let (_, vm) = f
        .request("POST", "/v1/vms", Some(&alice), json!({"name":"streams"}))
        .await;
    let id = vm["id"].as_str().unwrap();
    let directory = f._directory.path().join("vms").join(id);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("console.log"), "old combined output").unwrap();
    let path = format!("/v1/vms/{id}/logs");
    let (_, legacy) = f.request("GET", &path, Some(&alice), Value::Null).await;
    assert_eq!(legacy["stream"], "legacy");
    assert_eq!(legacy["text"], "old combined output");
    let (_, empty) = f
        .request(
            "GET",
            &format!("{path}?stream=serial"),
            Some(&alice),
            Value::Null,
        )
        .await;
    assert_eq!(empty["text"], "");
    assert_eq!(empty["legacy_available"], true);
    std::fs::write(directory.join("serial.log"), "guest\u{1b}[31m").unwrap();
    std::fs::write(directory.join("firecracker.log"), "api diagnostic").unwrap();
    for (stream, expected) in [
        ("serial", "guest\u{1b}[31m"),
        ("firecracker", "api diagnostic"),
        ("legacy", "old combined output"),
    ] {
        let (status, value) = f
            .request(
                "GET",
                &format!("{path}?stream={stream}"),
                Some(&alice),
                Value::Null,
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["text"], expected);
        assert_eq!(value["stream"], stream);
    }
    let (_, tail) = f
        .request(
            "GET",
            &format!("{path}?stream=serial&offset=5"),
            Some(&alice),
            Value::Null,
        )
        .await;
    assert_eq!(tail["text"], "\u{1b}[31m");
    assert_eq!(tail["offset"], 10);
    let (_, end) = f
        .request(
            "GET",
            &format!("{path}?stream=serial&offset=10"),
            Some(&alice),
            Value::Null,
        )
        .await;
    assert_eq!(end["text"], "");
    assert_eq!(end["offset"], 10);
    std::fs::write(directory.join("serial.log"), "new").unwrap();
    let (_, reset) = f
        .request(
            "GET",
            &format!("{path}?stream=serial&offset=10"),
            Some(&alice),
            Value::Null,
        )
        .await;
    assert_eq!(reset["reset"], true);
    assert_eq!(reset["offset"], 3);
    assert_eq!(reset["base64"], "bmV3");
    assert!(
        !f.request("GET", &path, Some(&reader), Value::Null)
            .await
            .0
            .is_success()
    );
    assert!(
        !f.request(
            "GET",
            &format!("{path}?stream=../../etc/passwd"),
            Some(&alice),
            Value::Null
        )
        .await
        .0
        .is_success()
    );
    std::fs::remove_file(directory.join("serial.log")).unwrap();
    std::os::unix::fs::symlink(directory.join("console.log"), directory.join("serial.log"))
        .unwrap();
    assert!(
        !f.request(
            "GET",
            &format!("{path}?stream=serial"),
            Some(&alice),
            Value::Null
        )
        .await
        .0
        .is_success()
    );
}

#[tokio::test]
async fn log_segments_are_selected_by_number_and_counted_on_every_page() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let (_, vm) = f
        .request("POST", "/v1/vms", Some(&alice), json!({"name":"rotated"}))
        .await;
    let id = vm["id"].as_str().unwrap();
    let directory = f._directory.path().join("vms").join(id);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("serial.log"), "live").unwrap();
    std::fs::write(directory.join("serial.log.1"), "rotated history").unwrap();
    let path = format!("/v1/vms/{id}/logs");
    let (status, live) = f.request("GET", &path, Some(&alice), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (&live["text"], &live["segments"]),
        (&json!("live"), &json!(1))
    );
    let (status, segment) = f
        .request(
            "GET",
            &format!("{path}?segment=1&offset=8"),
            Some(&alice),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(segment["text"], "history");
    assert_eq!(segment["offset"], 15);
    let (status, zero) = f
        .request(
            "GET",
            &format!("{path}?segment=0"),
            Some(&alice),
            Value::Null,
        )
        .await;
    assert_eq!((status, &zero["text"]), (StatusCode::OK, &json!("live")));
    let (status, _) = f
        .request(
            "GET",
            &format!("{path}?segment=2"),
            Some(&alice),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = f
        .request(
            "GET",
            &format!("{path}?segment=abc"),
            Some(&alice),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn attachment_listing_exposes_only_names_and_guest_metadata_to_owner_or_admin() {
    let f = Fixture::new().await;
    let admin = f.login("alice").await;
    let reader = f.login("reader").await;
    let owner = firemage_queries::user_by_name(&f.runtime.db, "reader")
        .await
        .unwrap()
        .unwrap();
    f.runtime
        .secrets()
        .await
        .unwrap()
        .put(
            &owner.id,
            "private-config",
            "secret-contents-never-returned",
        )
        .await
        .unwrap();
    let asset = f
        .runtime
        .assets()
        .upload_file_asset(
            &owner.id,
            firemage_wire::FileAssetUpload {
                alias: "source-archive".into(),
                filename: "source.tar.gz".into(),
            },
            b"asset-content-not-returned".to_vec(),
        )
        .await
        .unwrap();
    let spec = serde_json::from_value(json!({
        "name":"attached", "attachments":[{"asset_id":asset.id, "destination":"/workspace/source.tar.gz", "uid":1000, "gid":1001, "mode":416}],
        "secret_attachments":[{"secret":"private-config", "destination":"/root/.config/service.json"}],
        "files":[{"path":"setup-data", "content":"inline-content-not-returned", "destination":"/workspace/setup-data"}]
    })).unwrap();
    let vm = f.runtime.define(&owner.id, spec).await.unwrap();
    let attachment_id = vm.spec.attachments[0].attachment_id.as_deref().unwrap();
    firemage_wire::ensure_asset_id(attachment_id).unwrap();
    let path = format!("/v1/vms/{}/attachments", vm.id);
    for token in [&reader, &admin] {
        let (status, files) = f.request("GET", &path, Some(token), Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{files}");
        assert_eq!(
            files,
            json!([
                {"kind":"Asset", "name":"source-archive", "destination":"/workspace/source.tar.gz", "uid":1000, "gid":1001, "mode":416, "attachment_id":attachment_id, "refresh":"cached", "install":"every_start", "directory_mode":"replace"},
                {"kind":"Secret", "name":"private-config", "destination":"/root/.config/service.json", "uid":0, "gid":0, "mode":384, "attachment_id":null, "refresh":null, "install":null, "directory_mode":null},
                {"kind":"Boot file", "name":"setup-data", "destination":"/workspace/setup-data", "uid":0, "gid":0, "mode":420, "attachment_id":null, "refresh":null, "install":null, "directory_mode":null}
            ])
        );
        let encoded = files.to_string();
        for forbidden in [
            "secret-contents-never-returned",
            "asset-content-not-returned",
            "inline-content-not-returned",
            &asset.id,
        ] {
            assert!(!encoded.contains(forbidden));
        }
    }
    assert_eq!(
        f.request("GET", &path, None, Value::Null).await.0,
        StatusCode::UNAUTHORIZED
    );
    let foreign_owner = firemage_queries::user_by_name(&f.runtime.db, "alice")
        .await
        .unwrap()
        .unwrap();
    let foreign = f
        .runtime
        .define(
            &foreign_owner.id,
            serde_json::from_value(json!({"name":"foreign"})).unwrap(),
        )
        .await
        .unwrap();
    assert!(
        !f.request(
            "GET",
            &format!("/v1/vms/{}/attachments", foreign.id),
            Some(&reader),
            Value::Null
        )
        .await
        .0
        .is_success()
    );
}

#[tokio::test]
async fn guest_browser_authenticates_owner_and_requires_stopped_vm() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let bob = f.login("bob").await;
    let reader = f.login("reader").await;
    let (_, me) = f.request("GET", "/v1/me", Some(&reader), Value::Null).await;
    let owner = me["id"].as_str().unwrap();
    let vm = f
        .runtime
        .define(
            owner,
            serde_json::from_value(json!({"name":"browse"})).unwrap(),
        )
        .await
        .unwrap();
    for suffix in [
        "/directory?inode=2",
        "/files/download?inode=12&filename=result.bin",
    ] {
        let path = format!("/v1/vms/{}{suffix}", vm.id);
        assert_eq!(
            f.request("GET", &path, None, Value::Null).await.0,
            StatusCode::UNAUTHORIZED
        );
        for token in [&reader, &alice, &bob] {
            let (status, value) = f.request("GET", &path, Some(token), Value::Null).await;
            assert!(status.is_client_error(), "{status} {value}");
            assert_eq!(value["error"], "guest browsing requires a stopped VM");
        }
    }
}

#[tokio::test]
async fn run_routes_are_owner_scoped_and_only_jobs_take_overrides() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let bob = f.login("bob").await;
    let reader = f.login("reader").await;
    let (_, me) = f.request("GET", "/v1/me", Some(&reader), Value::Null).await;
    let owner = me["id"].as_str().unwrap();
    let oci = json!({"kind":"oci","image":"example/runner:stable","connection":{"route":{"mode":"direct"}}});
    let job = f
        .runtime
        .define(
            owner,
            serde_json::from_value(json!({"name":"job","kind":"job","rootfs":oci})).unwrap(),
        )
        .await
        .unwrap();
    let run = firemage_queries::insert_run(&f.runtime.db, owner, &job.id, None)
        .await
        .unwrap();
    firemage_queries::set_run_state(
        &f.runtime.db,
        run.clone(),
        firemage_wire::RunState::Stopped,
        None,
        Some(3),
        Some(1),
        None,
    )
    .await
    .unwrap();
    let runs = format!("/v1/vms/{}/runs", job.id);
    let (status, list) = f.request("GET", &runs, Some(&reader), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["runs"][0]["id"], run.id);
    assert_eq!(list["runs"][0]["exit_code"], 3);
    let one = format!("{runs}/{}", run.id);
    assert_eq!(
        f.request("GET", &one, Some(&reader), Value::Null).await.0,
        StatusCode::OK
    );
    assert_eq!(
        f.request("GET", &one, Some(&bob), Value::Null).await.0,
        StatusCode::OK,
        "administrators read any VM's runs"
    );
    for (method, path, body) in [
        ("DELETE", one.clone(), Value::Null),
        ("POST", format!("{runs}/delete"), json!({"ids":[run.id]})),
    ] {
        let (status, value) = f.request(method, &path, Some(&reader), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{value}");
    }
    // Alice's Job never resolves the reader's run: by id, or as a log/file selector.
    let (_, foreign) = f
        .request(
            "POST",
            "/v1/vms",
            Some(&alice),
            json!({"name":"other","kind":"job","rootfs":oci}),
        )
        .await;
    let foreign = foreign["id"].as_str().unwrap();
    for suffix in [
        format!("/runs/{}", run.id),
        format!("/logs?run={}", run.id),
        format!("/directory?inode=2&run={}", run.id),
        format!("/files?path=result&run={}", run.id),
    ] {
        let (status, value) = f
            .request(
                "GET",
                &format!("/v1/vms/{foreign}{suffix}"),
                Some(&alice),
                Value::Null,
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{suffix}: {value}");
        assert_eq!(value["error"], "run not found");
    }
    let (status, logs) = f
        .request(
            "GET",
            &format!("/v1/vms/{}/logs?run={}", job.id, run.id),
            Some(&reader),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{logs}");
    assert_eq!(logs["text"], "");
    assert_eq!(
        f.request(
            "GET",
            &format!("/v1/vms/{}/logs?run=../etc", job.id),
            Some(&reader),
            Value::Null
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (_, persistent) = f
        .request("POST", "/v1/vms", Some(&alice), json!({"name":"keep"}))
        .await;
    assert_eq!(persistent["spec"]["kind"], "persistent");
    let (status, value) = f
        .request(
            "POST",
            &format!("/v1/vms/{}/actions", persistent["id"].as_str().unwrap()),
            Some(&alice),
            json!({"action":"start","overrides":{"vcpus":2}}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"], "run overrides require a Job VM");
    let (status, value) = f
        .request(
            "POST",
            &format!("/v1/vms/{foreign}/actions"),
            Some(&alice),
            json!({"action":"start","overrides":{"vcpus":0}}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
    assert_eq!(value["error"], "vcpus must be 1-32");
    assert_eq!(
        f.request(
            "GET",
            &format!("/v1/vms/{foreign}"),
            Some(&alice),
            Value::Null
        )
        .await
        .1["state"],
        "defined"
    );
    for action in ["prepare", "launch"] {
        let (_, value) = f
            .request(
                "POST",
                &format!("/v1/vms/{foreign}/actions"),
                Some(&alice),
                json!({"action":action}),
            )
            .await;
        assert_eq!(value["error"], "Job VMs run only through start");
    }
}

#[tokio::test]
async fn concurrent_api_token_issuance_respects_the_user_limit() {
    let f = Fixture::new().await;
    let token = f.login("reader").await;
    let owner = firemage_queries::user_by_name(&f.runtime.db, "reader")
        .await
        .unwrap()
        .unwrap();
    let expires_at = firemage_queries::now() + 3600;
    for index in 0..255 {
        firemage_queries::insert_credential(
            &f.runtime.db,
            &owner.id,
            format!("seed-{index}"),
            "api",
            "existing",
            expires_at,
        )
        .await
        .unwrap();
    }
    let input = json!({"name":"last-slot", "expires_at":expires_at});
    let (left, right) = tokio::join!(
        f.request("POST", "/v1/apitokens", Some(&token), input.clone()),
        f.request("POST", "/v1/apitokens", Some(&token), input)
    );
    assert_ne!(left.0.is_success(), right.0.is_success());
    let rejected = if left.0.is_success() { right } else { left };
    assert_eq!(rejected.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        rejected.1["error"],
        "a user may hold at most 256 live API tokens"
    );
    assert_eq!(
        firemage_queries::api_tokens(&f.runtime.db, &owner.id)
            .await
            .unwrap()
            .len(),
        256
    );
}

#[tokio::test]
async fn updater_routes_require_admin_and_a_checked_release() {
    let f = Fixture::new().await;
    let reader = f.login("reader").await;
    let admin = f.login("alice").await;
    for (method, path, body) in [
        ("GET", "/v1/host/updates/status", Value::Null),
        ("POST", "/v1/host/updates/check", json!({})),
        (
            "POST",
            "/v1/host/updates/install",
            json!({"release_id":"a".repeat(64)}),
        ),
    ] {
        assert_eq!(
            f.request(method, path, None, body.clone()).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            f.request(method, path, Some(&reader), body).await.0,
            StatusCode::FORBIDDEN
        );
    }
    let (status, body) = f
        .request("GET", "/v1/host/updates/status", Some(&admin), Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["available"], false);
    let (status, body) = f
        .request(
            "POST",
            "/v1/host/updates/install",
            Some(&admin),
            json!({"release_id":"a".repeat(64)}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("check for updates")
    );
}

#[tokio::test]
async fn exact_host_check_is_admin_only_and_current_release_needs_no_fetch() {
    let f = Fixture::new().await;
    let reader = f.login("reader").await;
    let admin = f.login("alice").await;
    let body = json!({"version":env!("CARGO_PKG_VERSION")});
    assert_eq!(
        f.request(
            "POST",
            "/v1/host/updates/check",
            Some(&reader),
            body.clone()
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (code, checked) = f
        .request("POST", "/v1/host/updates/check", Some(&admin), body)
        .await;
    assert_eq!(code, StatusCode::OK, "{checked}");
    assert_eq!(checked["available"], false);
    assert_eq!(checked["current_version"], env!("CARGO_PKG_VERSION"));
    assert!(checked.get("release_id").is_none());
    for version in [
        "../latest",
        "01.2.3",
        "1.2.3-rc.1",
        "https://other.example.test",
    ] {
        let (code, _) = f
            .request(
                "POST",
                "/v1/host/updates/check",
                Some(&admin),
                json!({"version":version}),
            )
            .await;
        assert_eq!(code, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn latest_check_keeps_empty_object_and_null_request_compatibility() {
    let f = Fixture::new().await;
    let admin = f.login("alice").await;
    let mut runtime = f.runtime.clone();
    runtime.config.updater = Some(firemage_config::Updater {
        enabled: false,
        ..Default::default()
    });
    let disabled = Fixture {
        router: firemage_server::router(firemage_server::App::new(runtime.clone()).unwrap()),
        runtime,
        _directory: f._directory,
    };
    for body in [json!({}), Value::Null] {
        let (code, result) = disabled
            .request("POST", "/v1/host/updates/check", Some(&admin), body)
            .await;
        assert_eq!(code, StatusCode::CONFLICT);
        assert_eq!(result["error"], "updater is disabled");
    }
}

#[tokio::test]
async fn browser_updater_install_requires_origin_and_csrf() {
    let f = Fixture::new().await;
    let mut runtime = f.runtime.clone();
    runtime.config.public_url = Some("https://console.example.test".into());
    let router = firemage_server::router(firemage_server::App::new(runtime).unwrap());
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/browser/login")
                .header("origin", "https://console.example.test")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"username":"alice","password":"test-password-123"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let session: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
            .unwrap();
    for (origin, csrf) in [
        ("https://console.example.test", ""),
        (
            "https://other.example.test",
            session["csrf_token"].as_str().unwrap(),
        ),
    ] {
        for path in ["/v1/host/updates/check", "/v1/host/updates/install"] {
            let response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(path)
                        .header("cookie", &cookie)
                        .header("origin", origin)
                        .header("x-csrf-token", csrf)
                        .header("content-type", "application/json")
                        .body(Body::from(json!({"release_id":"a".repeat(64)}).to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
        }
    }
}

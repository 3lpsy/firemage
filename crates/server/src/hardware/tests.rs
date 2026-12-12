use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test]
async fn hardware_routes_preserve_roles_vm_scope_and_browser_csrf() {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let admin = firemage_queries::add_user(&db, "admin".into(), None, true, None)
        .await
        .unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, false, None)
        .await
        .unwrap();
    let other = firemage_queries::add_user(&db, "other".into(), None, false, None)
        .await
        .unwrap();
    let mut tokens = Vec::new();
    for user in [&admin, &owner, &other] {
        let token = firemage_auth::new_token("session");
        firemage_queries::insert_credential(
            &db,
            &user.id,
            firemage_auth::token_hash(&token),
            "session",
            "hardware-test",
            firemage_queries::now() + 3600,
        )
        .await
        .unwrap();
        tokens.push(token);
    }
    let spec: firemage_wire::VmSpec = serde_json::from_value(json!({"name":"device-lab"})).unwrap();
    let vm = firemage_queries::insert_vm(
        &db,
        &owner.id,
        "device-lab",
        serde_json::to_string(&spec).unwrap(),
        "/tmp/hardware-test-api.sock".into(),
    )
    .await
    .unwrap();
    let app = crate::App::new(firemage_runtime::Runtime::new(
        db,
        firemage_config::Server {
            public_url: Some("https://console.example.test".into()),
            ..Default::default()
        },
    ))
    .unwrap();
    let router = crate::router(app);
    let empty = json!({"revision":0,"desired":{"grants":[],"recording":false}});
    let missing = "00000000-0000-4000-8000-000000000001";
    let enrollment = json!({"observation":missing,"revision":1,"alias":"phone"});
    let vm_path = format!("/v1/vms/{}/hardware", vm.id);
    let request = |method: &str, path: &str, token: Option<&str>, body: &Value| {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        request.body(Body::from(body.to_string())).unwrap()
    };
    for (method, path, body) in [
        ("GET", "/v1/hardware".into(), Value::Null),
        ("POST", "/v1/hardware/devices".into(), enrollment.clone()),
        ("POST", "/v1/hardware/discovery".into(), json!({})),
        ("GET", vm_path.clone(), Value::Null),
        ("PUT", vm_path.clone(), empty.clone()),
        ("GET", "/v1/hardware/events".into(), Value::Null),
    ] {
        assert_eq!(
            router
                .clone()
                .oneshot(request(method, &path, None, &body))
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }
    for (method, path, body) in [
        ("POST", "/v1/hardware/devices".into(), enrollment),
        ("POST", "/v1/hardware/discovery".into(), json!({})),
        (
            "GET",
            format!("/v1/hardware/discovery/{missing}"),
            Value::Null,
        ),
        (
            "DELETE",
            format!("/v1/hardware/discovery/{missing}"),
            Value::Null,
        ),
        (
            "PUT",
            format!("/v1/hardware/devices/{missing}"),
            json!({"revision":1,"alias":"renamed"}),
        ),
        (
            "DELETE",
            format!("/v1/hardware/devices/{missing}?revision=1"),
            Value::Null,
        ),
    ] {
        assert_eq!(
            router
                .clone()
                .oneshot(request(method, &path, Some(&tokens[1]), &body))
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    for (method, path, body) in [
        ("GET", vm_path.clone(), Value::Null),
        ("PUT", vm_path.clone(), empty),
        (
            "GET",
            format!("/v1/hardware/events?vm={}", vm.id),
            Value::Null,
        ),
        ("GET", format!("{vm_path}/events"), Value::Null),
    ] {
        assert_eq!(
            router
                .clone()
                .oneshot(request(method, &path, Some(&tokens[2]), &body))
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    for token in [&tokens[0], &tokens[1]] {
        assert_eq!(
            router
                .clone()
                .oneshot(request("GET", &vm_path, Some(token), &Value::Null))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    }
    let inventory = router
        .clone()
        .oneshot(request(
            "GET",
            "/v1/hardware",
            Some(&tokens[1]),
            &Value::Null,
        ))
        .await
        .unwrap();
    assert_eq!(inventory.status(), StatusCode::OK);
    let inventory: Value =
        serde_json::from_slice(&to_bytes(inventory.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(inventory["observations"], json!([]));
    assert_eq!(inventory["devices"], json!([]));
    let csrf = Request::builder()
        .method("POST")
        .uri("/v1/hardware/discovery")
        .header("cookie", format!("__Host-firemage_session={}", tokens[0]))
        .header("origin", "https://console.example.test")
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(csrf).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let elevated = json!({"revision":0,"desired":{"grants":[],"recording":false},"admin":true});
    assert_eq!(
        router
            .oneshot(request("PUT", &vm_path, Some(&tokens[1]), &elevated))
            .await
            .unwrap()
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

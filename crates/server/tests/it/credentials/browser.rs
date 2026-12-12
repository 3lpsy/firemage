use super::fixture::{Fixture, body_value, send};
use axum::http::{StatusCode, header};
use serde_json::json;

#[tokio::test]
async fn browser_credential_mutations_require_origin_and_csrf() {
    let f = Fixture::new().await;
    let response = send(
        &f.router,
        "POST",
        "/v1/browser/login",
        &[("origin", "https://console.example.test".into())],
        json!({"username":"owner","password":"test-password-123"}).to_string(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let session = body_value(response).await;
    let csrf = session["csrf_token"].as_str().unwrap().to_string();
    let path = format!("/v1/vms/{}/identities", f.vm);
    let body = json!({"revision":0,"bindings":[]}).to_string();
    for headers in [
        vec![("cookie", cookie.clone())],
        vec![
            ("cookie", cookie.clone()),
            ("origin", "https://evil.example.test".into()),
            ("x-csrf-token", csrf.clone()),
        ],
    ] {
        assert_eq!(
            send(&f.router, "PUT", &path, &headers, body.clone())
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    let response = send(
        &f.router,
        "PUT",
        &path,
        &[
            ("cookie", cookie),
            ("origin", "https://console.example.test".into()),
            ("x-csrf-token", csrf),
        ],
        body,
    )
    .await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "{:?}",
        body_value(response).await
    );
}

#[tokio::test]
async fn user_disable_continues_after_request_cancellation() {
    let f = Fixture::new().await;
    let guard = f.runtime.lock("managed-identities").await;
    let router = f.router.clone();
    let token = f.other_token.clone();
    let owner = f.owner.clone();
    let request = tokio::spawn(async move {
        send(
            &router,
            "PUT",
            &format!("/v1/users/{owner}"),
            &[("authorization", format!("Bearer {token}"))],
            json!({"username":"owner","admin":false,"disabled":true}).to_string(),
        )
        .await
    });
    // The detached mutation retains the users lock while waiting for the credential drain lock.
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if tokio::time::timeout(
                std::time::Duration::from_millis(10),
                f.runtime.lock("users"),
            )
            .await
            .is_err()
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    request.abort();
    drop(guard);
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while !firemage_queries::user(&f.runtime.db, &f.owner)
            .await
            .unwrap()
            .disabled
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_ne!(f.owner, f.other);
}

use super::control_plane::Fixture;
use axum::http::StatusCode;
use serde_json::{Value, json};

// A provision token reaches its allowlist only and never mints a wider token.
#[tokio::test]
async fn provision_tokens_reach_only_their_allowlist() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let expires = firemage_queries::now() + 3600;
    let input = json!({"name": "terraform", "expires_at": expires, "scope": "provision"});
    let (status, created) = f
        .request("POST", "/v1/apitokens", Some(&alice), input)
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["scope"], "provision");
    assert!(created["id"].is_string());
    let token = created["token"].as_str().unwrap();
    for path in ["/v1/me", "/v1/secrets", "/v1/assets"] {
        let (status, body) = f.request("GET", path, Some(token), Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
    }
    for path in ["/v1/users", "/v1/vms", "/v1/networks"] {
        let (status, body) = f.request("GET", path, Some(token), Value::Null).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(
            body["error"],
            "this token's scope does not allow this request"
        );
    }
    let full = json!({"name": "wider", "expires_at": expires - 60, "scope": "full"});
    let (status, _) = f.request("POST", "/v1/apitokens", Some(token), full).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let narrow = json!({"name": "same", "expires_at": expires - 60, "scope": "provision"});
    let (status, _) = f
        .request("POST", "/v1/apitokens", Some(token), narrow)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, list) = f
        .request("GET", "/v1/apitokens", Some(&alice), Value::Null)
        .await;
    let scopes: Vec<_> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["scope"].clone())
        .collect();
    assert_eq!(scopes, vec![json!("provision"), json!("provision")]);
}

// A provision token cannot revoke a full token or a session of its account.
#[tokio::test]
async fn provision_tokens_revoke_only_provision_tokens() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let expires = firemage_queries::now() + 3600;
    let mint = |scope: &str| json!({"name": scope, "expires_at": expires, "scope": scope});
    let (_, full) = f
        .request("POST", "/v1/apitokens", Some(&alice), mint("full"))
        .await;
    let (_, provision) = f
        .request("POST", "/v1/apitokens", Some(&alice), mint("provision"))
        .await;
    let token = provision["token"].as_str().unwrap();
    let (_, sibling) = f
        .request("POST", "/v1/apitokens", Some(token), mint("provision"))
        .await;
    let delete = |id: &Value| format!("/v1/apitokens/{}", id.as_str().unwrap());
    let (status, _) = f
        .request("DELETE", &delete(&full["id"]), Some(token), Value::Null)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = f.request("GET", "/v1/me", Some(&alice), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = f
        .request("DELETE", &delete(&sibling["id"]), Some(token), Value::Null)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = f
        .request("DELETE", &delete(&full["id"]), Some(&alice), Value::Null)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

// A token rotates itself to a new one of its scope and lifetime and stops working at once;
// a session, or the old token again, cannot rotate.
#[tokio::test]
async fn an_api_token_rotates_itself_once() {
    let f = Fixture::new().await;
    let alice = f.login("alice").await;
    let expires = firemage_queries::now() + 3600;
    let input = json!({"name": "ci", "expires_at": expires, "scope": "provision"});
    let (_, created) = f
        .request("POST", "/v1/apitokens", Some(&alice), input)
        .await;
    let old = created["token"].as_str().unwrap();
    let (_, list) = f
        .request("GET", "/v1/apitokens", Some(old), Value::Null)
        .await;
    assert_eq!(list[0]["current"], json!(true), "{list}");
    let (status, rotated) = f
        .request("POST", "/v1/apitokens/rotate", Some(old), Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{rotated}");
    assert_eq!(rotated["scope"], "provision");
    assert_ne!(rotated["id"], created["id"]);
    let lifetime = rotated["expires_at"].as_i64().unwrap() - firemage_queries::now();
    assert!((3590..=3600).contains(&lifetime), "{lifetime}");
    let new = rotated["token"].as_str().unwrap();
    let (status, _) = f.request("GET", "/v1/me", Some(old), Value::Null).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = f
        .request("GET", "/v1/secrets", Some(new), Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = f
        .request("POST", "/v1/apitokens/rotate", Some(old), Value::Null)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = f
        .request("POST", "/v1/apitokens/rotate", Some(&alice), Value::Null)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

use super::fixture::Fixture;
use axum::http::StatusCode;
use serde_json::{Value, json};

#[tokio::test]
async fn reserved_binding_alias_is_rejected_without_changing_vm_grants() {
    let fixture = Fixture::new().await;
    let path = format!("/v1/vms/{}/identities", fixture.vm);
    let (status, error) = fixture
        .request(
            "PUT",
            &path,
            Some(&fixture.owner_token),
            json!({"revision":0,"bindings":[{
                "identity_id":fixture.key,"alias":"config","purpose":"git_signing"
            }]}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert!(error.to_string().contains("reserved"), "{error}");
    let (status, grants) = fixture
        .request("GET", &path, Some(&fixture.owner_token), Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{grants}");
    assert_eq!(grants["revision"], 0);
    assert!(grants["bindings"].as_array().unwrap().is_empty());
}

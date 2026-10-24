use super::*;
use std::cell::Cell;

#[test]
fn late_json_and_upload_responses_cannot_cross_accounts_or_expire_new_session() {
    let old = crate::session::generation();
    crate::session::advance_session();
    let notified = Cell::new(false);
    for path in ["/v1/vms", "/v1/assets", "/v1/snapshots/import"] {
        for status in [200, 201, 401] {
            let result = decode(status, r#"{"id":"previous-account"}"#, path, old, || {
                notified.set(true)
            });
            assert_eq!(
                result.unwrap_err().to_string(),
                "Session changed; retry the request"
            );
        }
    }
    assert!(!notified.get());
    let current = crate::session::generation();
    assert_eq!(
        decode(200, r#"{"id":"current"}"#, "/v1/vms", current, || {
            notified.set(true)
        })
        .unwrap()["id"],
        "current"
    );
    assert!(!notified.get());
    assert!(decode(401, "{}", "/v1/vms", current, || notified.set(true)).is_err());
    assert!(notified.get());
}

#[test]
fn failed_login_does_not_expire_an_existing_session() {
    let notified = Cell::new(false);
    assert!(
        decode(
            401,
            "{}",
            "/v1/browser/login",
            crate::session::generation(),
            || notified.set(true)
        )
        .is_err()
    );
    assert!(!notified.get());
}

#[test]
fn failures_keep_their_status_for_conflict_handling() {
    let current = crate::session::generation();
    let conflict = decode(
        409,
        r#"{"error":"asset changed"}"#,
        "/v1/assets/a/text",
        current,
        || {},
    )
    .unwrap_err();
    assert!(conflict.is_conflict());
    assert_eq!(conflict.to_string(), "asset changed (HTTP 409)");
    let invalid = decode(400, "not json", "/v1/assets/a/text", current, || {}).unwrap_err();
    assert!(!invalid.is_conflict());
    assert_eq!(invalid.to_string(), "Request failed (HTTP 400)");
}

#[test]
fn malformed_success_is_not_reported_as_a_saved_or_empty_resource() {
    let current = crate::session::generation();
    for body in ["<html>reverse proxy login</html>", "{", ""] {
        assert_eq!(
            decode(200, body, "/v1/config", current, || {})
                .unwrap_err()
                .to_string(),
            "Server returned invalid JSON"
        );
    }
    assert_eq!(
        decode(204, "", "/v1/secrets/item", current, || {}).unwrap(),
        Value::Null
    );
    assert_eq!(
        decode(200, "null", "/v1/vms/id/mounts/status", current, || {}).unwrap(),
        Value::Null
    );
}

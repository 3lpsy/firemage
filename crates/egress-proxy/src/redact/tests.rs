use super::*;
use hyper::header::HeaderValue;

#[test]
fn query_values_are_dropped_and_names_kept() {
    assert_eq!(
        path_with_query_names("/v1/items?token=abc&limit=5"),
        "/v1/items?token&limit"
    );
    assert_eq!(path_with_query_names("/plain"), "/plain");
    assert_eq!(path_with_query_names("/x?"), "/x");
    assert_eq!(path_with_query_names("/x?flag"), "/x?flag");
}

#[test]
fn snapshot_masks_written_sensitive_and_credential_headers() {
    let mut headers = HeaderMap::new();
    headers.insert("x-trace", HeaderValue::from_static("keep-me"));
    headers.insert("authorization", HeaderValue::from_static("guest-token"));
    headers.insert("cookie", HeaderValue::from_static("session=1"));
    headers.insert("x-api-key", HeaderValue::from_static("guest-key"));
    let mut secret = HeaderValue::from_static("s");
    secret.set_sensitive(true);
    headers.insert("x-signature", secret);
    headers.insert("x-bin", HeaderValue::from_bytes(b"\xff\xfe").unwrap());
    headers.insert("x-long", HeaderValue::from_str(&"a".repeat(600)).unwrap());
    let written = vec![HeaderName::from_static("x-api-key")];
    let out = snapshot(&headers, &written);
    assert_eq!(out["x-trace"], "keep-me");
    for name in ["authorization", "cookie", "x-api-key", "x-signature"] {
        assert_eq!(out[name], REDACTED, "{name}");
    }
    assert_eq!(out["x-bin"], "<binary 2 bytes>");
    assert!(out["x-long"].len() < 600 && out["x-long"].ends_with("..."));
}

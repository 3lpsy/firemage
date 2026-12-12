use super::http::{Headers, Reply, send};
use super::proxy::CountingProxy;
use super::sigv4::{amz_stamp, quote_path, sign, signing_key};
use super::store::ObjectStore;
use super::xml::texts;
use crate::jsonio::digest_bytes;
use crate::oracle::{Options, snapshot};
use serde_json::json;
use std::net::SocketAddr;
use std::time::{Duration, UNIX_EPOCH};

fn address(endpoint: &str) -> SocketAddr {
    endpoint.trim_start_matches("http://").parse().unwrap()
}

/// A request the store accepts: an AWS4 authorization header and the body's content hash.
fn signed(
    endpoint: &str,
    method: &str,
    target: &str,
    extra: &[(&str, &str)],
    body: &[u8],
) -> Reply {
    let mut headers: Headers = vec![
        ("Authorization".into(), "AWS4-HMAC-SHA256 test".into()),
        ("x-amz-content-sha256".into(), digest_bytes(body)),
    ];
    headers.extend(
        extra
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string())),
    );
    send(address(endpoint), method, target, &headers, body).unwrap()
}

fn store() -> (tempfile::TempDir, ObjectStore) {
    let directory = tempfile::tempdir().unwrap();
    let store = ObjectStore::start(&directory.path().join("objects")).unwrap();
    (directory, store)
}

#[test]
fn sigv4_matches_independent_hmac_chains() {
    let aws = signing_key(
        "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
        "20150830",
        "us-east-1",
        "iam",
    )
    .unwrap();
    assert_eq!(
        hex::encode(aws),
        "c4afb1cc5771d871763a393e44b703571b55cc28424d1a5e86da6ed3c154a4b9"
    );
    let headers = sign(
        "GK",
        &"2".repeat(64),
        "GET",
        "/files/",
        "list-type=2&max-keys=1000",
        "127.0.0.1:3900",
        "20261102T030405Z",
    )
    .unwrap();
    let authorization = &headers
        .iter()
        .find(|(name, _)| name == "Authorization")
        .unwrap()
        .1;
    assert!(
        authorization.ends_with(
            "Signature=29e62eea2ac1e60d7ae2eaa7b9bb6ce2268ab8f2abef6b07b05564d6a122f897"
        )
    );
    assert!(
        authorization
            .starts_with("AWS4-HMAC-SHA256 Credential=GK/20261102/garage/s3/aws4_request, ")
    );
    assert_eq!(
        amz_stamp(UNIX_EPOCH + Duration::from_secs(1_793_588_645)),
        "20261102T030405Z"
    );
    assert_eq!(
        amz_stamp(UNIX_EPOCH + Duration::from_secs(951_782_400)),
        "20000229T000000Z"
    );
    assert_eq!(quote_path("/files/a b/\u{fc}~"), "/files/a%20b/%C3%BC~");
}

#[test]
fn store_refuses_unsigned_requests_and_honors_preconditions() {
    let (_directory, store) = store();
    let endpoint = store.endpoint();
    let unsigned = send(address(&endpoint), "GET", "/files/a", &vec![], b"").unwrap();
    assert_eq!(unsigned.status, 403);
    assert_eq!(
        signed(
            &endpoint,
            "PUT",
            "/files/a",
            &[("If-None-Match", "*"), ("x-amz-meta-note", "one")],
            b"first"
        )
        .status,
        200
    );
    assert_eq!(
        signed(
            &endpoint,
            "PUT",
            "/files/a",
            &[("If-None-Match", "*")],
            b"again"
        )
        .status,
        412
    );
    assert_eq!(
        signed(
            &endpoint,
            "PUT",
            "/files/a",
            &[("If-Match", "\"wrong\"")],
            b"again"
        )
        .status,
        412
    );
    let tag = format!("\"{}\"", digest_bytes(b"first"));
    let got = signed(&endpoint, "GET", "/files/a", &[("If-Match", &tag)], b"");
    assert_eq!(
        (
            got.status,
            got.body.as_slice(),
            got.header("x-amz-meta-note")
        ),
        (200, &b"first"[..], Some("one"))
    );
    let head = signed(&endpoint, "HEAD", "/files/a", &[], b"");
    assert_eq!(
        (head.header("content-length"), head.body.len()),
        (Some("5"), 0)
    );
    assert_eq!(
        signed(&endpoint, "DELETE", "/files/a", &[], b"").status,
        204
    );
    assert_eq!(signed(&endpoint, "GET", "/files/a", &[], b"").status, 404);
    assert_eq!(
        store.counts(),
        json!({"PUT": 3, "GET": 2, "HEAD": 1, "DELETE": 1})
    );
}

#[test]
fn multipart_uploads_complete_abort_and_fail_on_request() {
    let (_directory, store) = store();
    let endpoint = store.endpoint();
    let create = signed(
        &endpoint,
        "POST",
        "/files/big?uploads=",
        &[("x-amz-meta-kind", "big")],
        b"",
    );
    let id = texts(&String::from_utf8_lossy(&create.body), "UploadId").remove(0);
    let one = signed(
        &endpoint,
        "PUT",
        &format!("/files/big?uploadId={id}&partNumber=1"),
        &[],
        b"abc",
    );
    let two = signed(
        &endpoint,
        "PUT",
        &format!("/files/big?uploadId={id}&partNumber=2"),
        &[],
        b"def",
    );
    let part = |number: u32, reply: &Reply| {
        format!(
            "<Part><PartNumber>{number}</PartNumber><ETag>{}</ETag></Part>",
            reply.header("etag").unwrap()
        )
    };
    let wrong = format!(
        "<CompleteMultipartUpload>{}</CompleteMultipartUpload>",
        part(1, &one)
    );
    assert_eq!(
        signed(
            &endpoint,
            "POST",
            &format!("/files/big?uploadId={id}"),
            &[],
            wrong.as_bytes()
        )
        .status,
        400
    );
    store.set_fail_completion(true);
    let body = format!(
        "<CompleteMultipartUpload>{}{}</CompleteMultipartUpload>",
        part(1, &one),
        part(2, &two)
    );
    assert_eq!(
        signed(
            &endpoint,
            "POST",
            &format!("/files/big?uploadId={id}"),
            &[],
            body.as_bytes()
        )
        .status,
        500
    );
    store.set_fail_completion(false);
    assert!(store.has_uploads());
    assert_eq!(
        signed(
            &endpoint,
            "POST",
            &format!("/files/big?uploadId={id}"),
            &[],
            body.as_bytes()
        )
        .status,
        200
    );
    assert!(!store.has_uploads());
    let got = signed(&endpoint, "GET", "/files/big", &[], b"");
    assert_eq!(
        (got.body.as_slice(), got.header("x-amz-meta-kind")),
        (&b"abcdef"[..], Some("big"))
    );
    let again = signed(&endpoint, "POST", "/files/other?uploads=", &[], b"");
    let id = texts(&String::from_utf8_lossy(&again.body), "UploadId").remove(0);
    signed(
        &endpoint,
        "PUT",
        &format!("/files/other?uploadId={id}&partNumber=1"),
        &[],
        b"x",
    );
    assert_eq!(
        signed(
            &endpoint,
            "DELETE",
            &format!("/files/other?uploadId={id}"),
            &[],
            b""
        )
        .status,
        204
    );
    assert!(!store.has_uploads());
    assert_eq!(store.count_of("MULTIPART_ABORT"), 1);
    assert_eq!(store.count_of("MULTIPART_COMPLETE"), 3);
}

#[test]
fn listing_pages_by_continuation_token() {
    let (_directory, store) = store();
    let endpoint = store.endpoint();
    for key in ["a/1", "a/2", "a/3", "b/1"] {
        signed(
            &endpoint,
            "PUT",
            &format!("/files/{key}"),
            &[],
            key.as_bytes(),
        );
    }
    let first = String::from_utf8_lossy(
        &signed(
            &endpoint,
            "GET",
            "/files/?list-type=2&prefix=a%2F&max-keys=2",
            &[],
            b"",
        )
        .body,
    )
    .into_owned();
    assert_eq!(texts(&first, "IsTruncated"), ["true"]);
    assert_eq!(texts(&first, "Key"), ["a/1", "a/2"]);
    let token = texts(&first, "NextContinuationToken").remove(0);
    let second = String::from_utf8_lossy(
        &signed(
            &endpoint,
            "GET",
            &format!("/files/?list-type=2&prefix=a/&continuation-token={token}"),
            &[],
            b"",
        )
        .body,
    )
    .into_owned();
    assert_eq!(
        (texts(&second, "Key"), texts(&second, "IsTruncated")),
        (vec!["a/3".to_owned()], vec!["false".to_owned()])
    );
    assert_eq!(store.count_of("LIST"), 2);
}

#[test]
fn object_oracle_rebuilds_trees_from_bodies_and_entry_metadata() {
    let (directory, store) = store();
    let tree = directory.path().join("tree");
    crate::corpus::tree(&tree, 2, 16, false, false, false).unwrap();
    std::os::unix::fs::symlink("target", tree.join("link")).unwrap();
    let expected = snapshot(&tree, &Options::default()).unwrap();
    let endpoint = store.endpoint();
    for key in ["d0000/f000000", "d0000/f000001"] {
        store.put_file(key, &tree.join(key)).unwrap();
    }
    let entry = br#"{"kind":{"kind":"symlink"},"mode":511,"xattrs":{}}"#;
    let sha = digest_bytes(entry);
    signed(
        &endpoint,
        "PUT",
        &format!("/files/.firemage-mount/metadata/{sha}"),
        &[],
        entry,
    );
    signed(
        &endpoint,
        "PUT",
        "/files/link",
        &[("x-amz-meta-firemage-entry-ref", &sha)],
        b"target",
    );
    store.verify(&expected).unwrap();
    signed(&endpoint, "PUT", "/files/d0000/f000001", &[], b"changed");
    let error = store.verify(&expected).unwrap_err();
    assert!(
        error
            .message
            .starts_with("independent S3 body/metadata oracle"),
        "{}",
        error.message
    );
    signed(
        &endpoint,
        "PUT",
        "/files/d0000/f000001",
        &[],
        &std::fs::read(tree.join("d0000/f000001")).unwrap(),
    );
    signed(&endpoint, "POST", "/files/orphan?uploads=", &[], b"");
    assert_eq!(
        store.verify(&expected).unwrap_err().message,
        "orphan multipart uploads remain"
    );
}

#[test]
fn counting_proxy_relays_and_labels_operations() {
    let (_directory, store) = store();
    let mut proxy = CountingProxy::start(address(&store.endpoint()).port()).unwrap();
    let endpoint = proxy.endpoint();
    assert_eq!(
        signed(&endpoint, "PUT", "/files/k", &[], b"value").status,
        200
    );
    assert_eq!(
        signed(&endpoint, "GET", "/files/k", &[], b"").body,
        b"value"
    );
    assert_eq!(
        signed(&endpoint, "HEAD", "/files/k", &[], b"").header("content-length"),
        Some("5")
    );
    signed(&endpoint, "GET", "/files/?list-type=2", &[], b"");
    signed(&endpoint, "POST", "/files/k?uploads=", &[], b"");
    assert_eq!(
        proxy.counts(),
        json!({"PUT": 1, "GET": 1, "HEAD": 1, "LIST": 1, "MULTIPART_CREATE": 1})
    );
    proxy.clear();
    assert_eq!(proxy.counts(), json!({}));
    proxy.close();
}

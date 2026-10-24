use super::fixtures::{Server, digest};
use crate::{RegistryOptions, registry::Registry};
use axum::{Router, http::Method, routing::get};
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn manifest(config: &[u8]) -> Vec<u8> {
    serde_json::to_vec(&json!({"schemaVersion":2,
        "config":{"mediaType":"application/vnd.oci.image.config.v1+json","digest":digest(config),"size":config.len()},"layers":[]})).unwrap()
}

#[tokio::test]
async fn a_tag_resolves_once_per_pull_and_later_documents_stay_on_its_digest() {
    let original = manifest(b"original");
    let changed = manifest(b"changed");
    let pin = digest(&original);
    let gets = Arc::new(AtomicUsize::new(0));
    let handler_gets = gets.clone();
    let tagged = original.clone();
    let header = pin.clone();
    let server = Server::start(
        Router::new()
            .route(
                "/v2/test/image/manifests/latest",
                get(move |method: Method| {
                    // An anonymous HEAD is unconfirmed, so the GET decides; the tag then moves.
                    let first =
                        method != Method::GET || handler_gets.fetch_add(1, Ordering::SeqCst) == 0;
                    let body = if first {
                        tagged.clone()
                    } else {
                        changed.clone()
                    };
                    let header = header.clone();
                    async move { ([("docker-content-digest", header)], body) }
                }),
            )
            .route(
                &format!("/v2/test/image/manifests/{pin}"),
                get(move || {
                    let body = original.clone();
                    async move { body }
                }),
            )
            .route(
                &format!("/v2/test/image/blobs/{}", digest(b"original")),
                get(|| async { b"original".as_slice() }),
            ),
    )
    .await;
    let (_cache, mut pull) = server.pull(":latest");
    let first = pull.manifest().await.unwrap();
    assert_eq!(pull.registry.reference.digest(), Some(pin.as_str()));
    assert_eq!(pull.config(first.config()).await.unwrap(), b"original");
    let second = pull.manifest().await.unwrap();
    assert_eq!(first.config().digest(), second.config().digest());
    assert_eq!(gets.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn tag_without_digest_header_resolves_from_content() {
    let bytes = manifest(b"config");
    let pin = digest(&bytes);
    let server = Server::start(Router::new().route(
        "/v2/test/image/manifests/stable",
        get(move || {
            let bytes = bytes.clone();
            async move { bytes }
        }),
    ))
    .await;
    let (_cache, mut pull) = server.pull(":stable");
    pull.manifest().await.unwrap();
    assert_eq!(pull.registry.reference.digest(), Some(pin.as_str()));
}

#[tokio::test]
async fn tag_rejects_mismatched_or_malformed_advertised_digest() {
    for header in [digest(b"wrong"), "sha256:invalid".to_owned()] {
        let server = Server::start(Router::new().route(
            "/v2/test/image/manifests/stable",
            get(move || {
                let header = header.clone();
                async move { ([("docker-content-digest", header)], manifest(b"config")) }
            }),
        ))
        .await;
        let (_cache, mut pull) = server.pull(":stable");
        assert!(pull.manifest().await.is_err());
        assert!(pull.registry.reference.digest().is_none());
    }
}

#[test]
fn optional_digest_still_rejects_malformed_references() {
    for image in [
        "registry.example/image:",
        "registry.example/image@sha256:bad",
        "https://registry.example/image:latest",
    ] {
        assert!(Registry::new(image, &RegistryOptions::default()).is_err());
    }
    let registry = Registry::new("registry.example/image", &RegistryOptions::default()).unwrap();
    assert_eq!(registry.reference.tag(), Some("latest"));
}

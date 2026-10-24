use super::{
    fake::{Fake, Heads, paths, robot, token},
    fixtures::digest,
    images::{TestImage, gzip_layer, layer},
};
use crate::{Cache, RegistryCredentials};
use axum::http::{Method, StatusCode};

const MIB: u64 = 1024 * 1024;

fn cache() -> (tempfile::TempDir, Cache) {
    let root = tempfile::tempdir().unwrap();
    let cache = Cache::open(root.path(), 1 << 30).unwrap();
    (root, cache)
}

async fn private(heads: Heads, image: &TestImage) -> Fake {
    let fake = Fake::start(true, heads).await;
    fake.add("test/image", image);
    fake.tag("test/image", "latest", image);
    fake
}

#[tokio::test]
async fn a_cached_tag_costs_one_authenticated_head_and_no_get() {
    let image = TestImage::new(vec![layer(0, b"zero"), layer(1, b"one")], true);
    let fake = private(Heads::Normal, &image).await;
    let (_root, cache) = cache();
    let reference = fake.reference("test/image", ":latest");
    fake.pull(&reference, &cache, robot("secret"), 16 * MIB)
        .await
        .unwrap();
    fake.take_log();
    fake.pull(&reference, &cache, robot("secret"), 16 * MIB)
        .await
        .unwrap();
    let log = fake.take_log();
    assert!(paths(&log, Method::GET).is_empty(), "{log:?}");
    let tag = "/v2/test/image/manifests/latest";
    assert_eq!(
        paths(&log, Method::HEAD),
        [tag, tag],
        "challenge, then confirm"
    );
}

#[tokio::test]
async fn a_moved_tag_downloads_only_its_new_manifest_config_and_layers() {
    let shared = layer(0, b"shared");
    let first = TestImage::new(vec![shared.clone(), layer(1, b"first")], false);
    let second = TestImage::new(vec![shared, layer(2, b"second")], false);
    let fake = private(Heads::Normal, &first).await;
    fake.add("test/image", &second);
    let (_root, cache) = cache();
    let reference = fake.reference("test/image", ":latest");
    fake.pull(&reference, &cache, robot("secret"), 16 * MIB)
        .await
        .unwrap();
    fake.tag("test/image", "latest", &second);
    fake.take_log();
    fake.pull(&reference, &cache, robot("secret"), 16 * MIB)
        .await
        .unwrap();
    let mut gets = paths(&fake.take_log(), Method::GET);
    gets.sort();
    let mut expected = vec![
        format!("/v2/test/image/manifests/{}", digest(&second.manifest)),
        format!("/v2/test/image/blobs/{}", digest(&second.config)),
        format!("/v2/test/image/blobs/{}", digest(&second.layers[1].blob)),
    ];
    expected.sort();
    assert_eq!(gets, expected);
}

#[tokio::test]
async fn a_cached_pin_is_confirmed_by_head_or_by_one_manifest_get() {
    let image = TestImage::new(vec![layer(0, b"zero")], false);
    let refused = Heads::Status(StatusCode::METHOD_NOT_ALLOWED);
    for (heads, credentials) in [
        (Heads::Normal, robot("secret")),
        (Heads::Normal, token("robot-token")),
        (refused, robot("secret")),
    ] {
        let fake = private(heads, &image).await;
        let (_root, cache) = cache();
        let reference = fake.reference("test/image", &image.pin());
        for _ in 0..2 {
            fake.take_log();
            fake.pull(&reference, &cache, credentials.clone(), 16 * MIB)
                .await
                .unwrap();
        }
        let log = fake.take_log();
        let manifest = format!("/v2/test/image/manifests/{}", digest(&image.manifest));
        if heads == Heads::Normal {
            assert!(paths(&log, Method::GET).is_empty(), "{log:?}");
            // Even a configured token confirms only after the bare HEAD was refused.
            assert_eq!(paths(&log, Method::HEAD), [manifest.clone(), manifest]);
        } else {
            assert_eq!(paths(&log, Method::GET), [manifest]);
        }
    }
}

#[tokio::test]
async fn cached_content_needs_the_registry_to_accept_this_pulls_credentials() {
    let image = TestImage::new(vec![layer(0, b"zero")], false);
    let fake = private(Heads::Normal, &image).await;
    let (_root, cache) = cache();
    let reference = fake.reference("test/image", &image.pin());
    fake.pull(&reference, &cache, robot("secret"), 16 * MIB)
        .await
        .unwrap();
    fake.take_log();
    for credentials in [RegistryCredentials::Anonymous, robot("wrong")] {
        let result = fake.pull(&reference, &cache, credentials, 16 * MIB).await;
        assert!(result.is_err());
    }
    let log = fake.take_log();
    assert!(log.iter().all(|(.., status)| *status == 401), "{log:?}");
}

#[tokio::test]
async fn an_unchallenged_head_never_confirms_cached_content() {
    let image = TestImage::new(vec![layer(0, b"zero")], false);
    // A forged configured token goes out unasked; an open HEAD route must not vouch for it.
    let pulls = [
        (RegistryCredentials::Anonymous, "username/password"),
        (token("forged"), "rejected the configured bearer token"),
    ];
    for heads in [Heads::Open, Heads::OpenWithoutDigest] {
        let fake = private(heads, &image).await;
        let (_root, cache) = cache();
        for suffix in [image.pin(), ":latest".into()] {
            let reference = fake.reference("test/image", &suffix);
            fake.pull(&reference, &cache, robot("secret"), 16 * MIB)
                .await
                .unwrap();
            for (credentials, expected) in pulls.clone() {
                fake.take_log();
                let error = fake
                    .pull(&reference, &cache, credentials, 16 * MIB)
                    .await
                    .unwrap_err();
                assert!(error.to_string().contains(expected), "{error}");
                let log = fake.take_log();
                assert_eq!(paths(&log, Method::GET).len(), 1, "{log:?}");
            }
        }
    }
}

#[tokio::test]
async fn cached_blobs_are_reused_only_from_the_source_that_served_them() {
    let image = TestImage::new(vec![layer(0, b"zero")], false);
    let fake = private(Heads::Normal, &image).await;
    let (_root, cache) = cache();
    let reference = fake.reference("test/image", &image.pin());
    fake.pull(&reference, &cache, robot("secret"), 16 * MIB)
        .await
        .unwrap();
    // Another origin and another repository serve the documents but not the layer.
    let other = Fake::start(false, Heads::Normal).await;
    for (registry, repository) in [(&other, "test/image"), (&fake, "test/other")] {
        let base = format!("/v2/{repository}");
        let manifest = format!("{base}/manifests/{}", digest(&image.manifest));
        registry.put(manifest, image.manifest.clone());
        let config = format!("{base}/blobs/{}", digest(&image.config));
        registry.put(config, image.config.clone());
        let reference = registry.reference(repository, &image.pin());
        let error = registry
            .pull(&reference, &cache, robot("secret"), 16 * MIB)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("HTTP 404"), "{error}");
    }
}

#[tokio::test]
async fn a_corrupt_cached_layer_is_fetched_again_within_the_same_pull() {
    let image = TestImage::new(vec![layer(0, b"zero")], false);
    let fake = private(Heads::Normal, &image).await;
    let (root, cache) = cache();
    let reference = fake.reference("test/image", &image.pin());
    fake.pull(&reference, &cache, robot("secret"), 16 * MIB)
        .await
        .unwrap();
    let layer = &image.layers[0].blob;
    let blob = root.path().join("blobs/sha256").join(&digest(layer)[7..]);
    std::fs::write(&blob, vec![0; layer.len()]).unwrap();
    fake.take_log();
    fake.pull(&reference, &cache, robot("secret"), 16 * MIB)
        .await
        .unwrap();
    let gets = paths(&fake.take_log(), Method::GET);
    assert_eq!(gets, [format!("/v2/test/image/blobs/{}", digest(layer))]);
    assert_eq!(&std::fs::read(&blob).unwrap(), layer);
}

#[tokio::test]
async fn an_extraction_budget_failure_keeps_the_cached_layer() {
    let image = TestImage::new(vec![gzip_layer(0, &vec![0; 17 * MIB as usize])], false);
    let fake = private(Heads::Normal, &image).await;
    let (root, cache) = cache();
    let reference = fake.reference("test/image", &image.pin());
    fake.pull(&reference, &cache, robot("secret"), 32 * MIB)
        .await
        .unwrap();
    let error = fake
        .pull(&reference, &cache, robot("secret"), 16 * MIB)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("byte limit"), "{error}");
    let blob = &digest(&image.layers[0].blob)[7..];
    assert!(root.path().join("blobs/sha256").join(blob).exists());
}

#[tokio::test]
async fn a_cached_blob_over_4_mib_is_never_read_as_a_manifest() {
    let large = layer(0, &vec![7; 5 * MIB as usize]);
    let image = TestImage::new(vec![large.clone()], false);
    let fake = private(Heads::Normal, &image).await;
    let (_root, cache) = cache();
    let reference = fake.reference("test/image", &image.pin());
    fake.pull(&reference, &cache, robot("secret"), 16 * MIB)
        .await
        .unwrap();
    // The registry now names that cached layer as a tag's root manifest.
    fake.put("/v2/test/image/manifests/evil".into(), large.blob.clone());
    let by_digest = format!("/v2/test/image/manifests/{}", digest(&large.blob));
    fake.put(by_digest, large.blob.clone());
    let reference = fake.reference("test/image", ":evil");
    let error = fake
        .pull(&reference, &cache, robot("secret"), 16 * MIB)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("size limit"), "{error}");
}

use super::{
    fake::{Fake, Heads, paths, robot},
    fixtures::{Server, digest},
    images::{TestImage, layer},
    routed_fixture::Proxy,
};
use crate::{Cache, RegistryCredentials, RegistryOptions, registry::Registry};
use axum::{
    Router,
    http::{HeaderMap, Method, StatusCode},
    response::IntoResponse,
    routing::get,
};
use std::sync::{Arc, Mutex, atomic::Ordering};

#[tokio::test]
async fn explicit_route_covers_anonymous_pulls_and_authenticated_cache_heads() {
    let proxy = Proxy::start().await;
    let image = TestImage::new(vec![layer(0, b"routed")], false);
    for authenticated in [false, true] {
        let fake = Fake::start(authenticated, Heads::Normal).await;
        fake.add("test/image", &image);
        fake.tag("test/image", "latest", &image);
        let root = tempfile::tempdir().unwrap();
        let cache = Cache::open(root.path(), 1 << 30).unwrap();
        let options = RegistryOptions {
            credentials: if authenticated {
                robot("secret")
            } else {
                RegistryCredentials::Anonymous
            },
            ca_pem: Some(fake.server.pem.clone()),
            routed_client: Some(proxy.route(fake.server.pem.clone())),
            cache: Some(cache),
            ..Default::default()
        };
        let reference = fake.reference("test/image", ":latest");
        let target = fake.server.origin.trim_start_matches("https://");
        for cached in [false, true] {
            let parent = tempfile::tempdir().unwrap();
            let unpacked = crate::unpack(&reference, parent.path(), &options, 16 << 20, None)
                .await
                .unwrap();
            assert!(unpacked.has_file("/etc/layer-0").unwrap());
            drop(unpacked);
            let requests = fake.take_log();
            let targets = proxy.take_targets();
            assert_eq!(
                targets.len(),
                requests.len(),
                "every registry request must traverse the selected proxy"
            );
            assert!(targets.iter().all(|seen| seen == target));
            if cached && authenticated {
                assert_eq!(paths(&requests, Method::HEAD).len(), 2);
                assert!(paths(&requests, Method::GET).is_empty());
            } else if !cached {
                assert!(
                    requests
                        .iter()
                        .any(|(method, path, status)| *method == Method::GET
                            && path.contains("/blobs/")
                            && *status == 200)
                );
            }
        }
        proxy.denied.store(true, Ordering::Release);
        let parent = tempfile::tempdir().unwrap();
        assert!(
            crate::unpack(&reference, parent.path(), &options, 16 << 20, None)
                .await
                .is_err()
        );
        assert!(
            fake.take_log().is_empty(),
            "a refused proxy must not fall back to the live registry or authorize cached bytes"
        );
        assert_eq!(proxy.take_targets(), [target]);
        proxy.denied.store(false, Ordering::Release);
    }
}

#[tokio::test]
async fn explicit_route_covers_token_realm_and_cdn_without_leaking_credentials() {
    let proxy = Proxy::start().await;
    let token_auth = Arc::new(Mutex::new(Vec::new()));
    let capture = token_auth.clone();
    let token = Server::start(Router::new().fallback(get(move |headers: HeaderMap| {
        let capture = capture.clone();
        async move {
            capture
                .lock()
                .unwrap()
                .push(headers.get("authorization").cloned());
            axum::Json(serde_json::json!({"access_token": "pull-token"}))
        }
    })))
    .await;
    let cdn_auth = Arc::new(Mutex::new(Vec::new()));
    let capture = cdn_auth.clone();
    let cdn = Server::start(Router::new().fallback(get(move |headers: HeaderMap| {
        let capture = capture.clone();
        async move {
            capture
                .lock()
                .unwrap()
                .push(headers.get("authorization").cloned());
            "layer"
        }
    })))
    .await;
    let realm = format!("{}/token", token.origin);
    let challenge = format!("Bearer realm=\"{realm}\",service=\"registry\"");
    let redirect = format!("{}/signed?signature=private", cdn.origin);
    let registry = Server::start(Router::new().fallback(get(move |headers: HeaderMap| {
        let challenge = challenge.clone();
        let redirect = redirect.clone();
        async move {
            if headers
                .get("authorization")
                .is_some_and(|value| value == "Bearer pull-token")
            {
                (StatusCode::TEMPORARY_REDIRECT, [("location", redirect)]).into_response()
            } else {
                (StatusCode::UNAUTHORIZED, [("www-authenticate", challenge)]).into_response()
            }
        }
    })))
    .await;
    let ca = format!("{}{}{}", registry.pem, token.pem, cdn.pem);
    let mut client = Registry::new(
        &registry.image(&digest(b"layer")),
        &RegistryOptions {
            credentials: robot("secret"),
            token_realm: Some(realm),
            ca_pem: Some(ca.clone()),
            routed_client: Some(proxy.route(ca)),
            ..Default::default()
        },
    )
    .unwrap();
    let response = client
        .get(
            client.origin.join("v2/test/image/blobs/layer").unwrap(),
            true,
        )
        .await
        .unwrap();
    assert_eq!(response.text().await.unwrap(), "layer");
    assert_eq!(
        proxy.take_targets(),
        [
            registry.origin.trim_start_matches("https://"),
            token.origin.trim_start_matches("https://"),
            registry.origin.trim_start_matches("https://"),
            cdn.origin.trim_start_matches("https://"),
        ]
    );
    assert_eq!(
        token_auth.lock().unwrap().as_slice(),
        [Some("Basic cm9ib3Q6c2VjcmV0".parse().unwrap())]
    );
    assert_eq!(cdn_auth.lock().unwrap().as_slice(), [None]);
}

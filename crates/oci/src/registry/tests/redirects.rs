use super::fixtures::{Server, digest};
use crate::{RegistryOptions, registry::Registry};
use axum::{
    Router,
    http::{HeaderMap, StatusCode},
    routing::get,
};
use firemage_outbound::PublicResolver;

// A registry with the public-only check, allowlisting its own loopback origin plus `allowed`.
fn registry(server: &Server, allowed: &[&str]) -> Registry {
    let mut hosts = vec!["127.0.0.1".to_owned()];
    hosts.extend(allowed.iter().map(|host| host.to_string()));
    let resolver = PublicResolver::new(&hosts);
    let client = reqwest::Client::builder()
        .add_root_certificate(reqwest::Certificate::from_pem(server.pem.as_bytes()).unwrap())
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(std::sync::Arc::new(resolver.clone()))
        .build()
        .unwrap();
    let options = RegistryOptions {
        http_client: Some(client),
        public_only: Some(resolver),
        ..Default::default()
    };
    Registry::new(&server.image(&digest(b"layer")), &options).unwrap()
}

#[tokio::test]
async fn blob_redirects_to_private_hosts_are_refused_unless_allowlisted() {
    let server = Server::start(
        Router::new()
            .route(
                "/metadata",
                get(|| async {
                    let location = "https://169.254.169.254/blob";
                    (StatusCode::TEMPORARY_REDIRECT, [("location", location)])
                }),
            )
            .route(
                "/loopback-name",
                get(|headers: HeaderMap| async move {
                    let host = headers["host"].to_str().unwrap();
                    let location =
                        format!("https://{}/blob", host.replace("127.0.0.1", "localhost"));
                    (StatusCode::TEMPORARY_REDIRECT, [("location", location)])
                }),
            )
            .route("/blob", get(|| async { "layer" })),
    )
    .await;
    let mut refused = registry(&server, &[]);
    let url = refused.origin.join("metadata").unwrap();
    let error = refused.get(url, true).await.unwrap_err().to_string();
    assert!(error.contains("public destination"), "{error}");
    let url = refused.origin.join("loopback-name").unwrap();
    assert!(refused.get(url.clone(), true).await.is_err());
    let mut allowed = registry(&server, &["localhost"]);
    let response = allowed.get(url, true).await.unwrap();
    assert_eq!(response.text().await.unwrap(), "layer");
}

#[tokio::test]
async fn a_trusted_token_realm_on_a_private_literal_ip_is_refused() {
    let server = Server::start(Router::new().fallback(get(|| async {
        let challenge = "Bearer realm=\"https://127.0.0.2/token\",service=\"registry\"";
        (StatusCode::UNAUTHORIZED, [("www-authenticate", challenge)])
    })))
    .await;
    let mut refused = registry(&server, &[]);
    refused.options.token_realm = Some("https://127.0.0.2/token".into());
    let url = refused.origin.join("v2/").unwrap();
    let error = refused.get(url, false).await.unwrap_err().to_string();
    assert!(error.contains("public destination"), "{error}");
}

#[test]
fn a_private_registry_origin_is_refused_unless_allowlisted() {
    let options = RegistryOptions {
        public_only: Some(PublicResolver::default()),
        ..Default::default()
    };
    assert!(Registry::new("10.0.0.5/test/image:1", &options).is_err());
    let options = RegistryOptions {
        public_only: Some(PublicResolver::new(&["10.0.0.5".into()])),
        ..Default::default()
    };
    Registry::new("10.0.0.5/test/image:1", &options).unwrap();
}

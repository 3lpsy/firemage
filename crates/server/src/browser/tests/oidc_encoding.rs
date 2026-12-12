use super::{app, body, send};
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode, header},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

#[tokio::test]
async fn confidential_oidc_login_preserves_client_credentials() {
    for (client_id, secret, encoded) in [
        (
            "ordinary-client",
            "ordinary-secret",
            "ordinary-client:ordinary-secret",
        ),
        (
            "client:id+% space",
            "secret+%2B: end",
            "client%3Aid%2B%25+space:secret%2B%252B%3A+end",
        ),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let issuer = format!("http://{}", listener.local_addr().unwrap());
        let discovery = json!({
            "issuer": issuer,
            "authorization_endpoint": format!("{issuer}/authorize"),
            "token_endpoint": format!("{issuer}/token"),
            "jwks_uri": format!("{issuer}/keys")
        });
        let nonce = Arc::new(Mutex::new(String::new()));
        let token_nonce = nonce.clone();
        let token_issuer = issuer.clone();
        let mock = Router::new()
            .route(
                "/.well-known/openid-configuration",
                get(move || async move { Json(discovery) }),
            )
            .route(
                "/keys",
                get(|| async {
                    Json(serde_json::from_str::<Value>(include_str!("../test_jwks.json")).unwrap())
                }),
            )
            .route(
                "/token",
                post(move |headers: HeaderMap| {
                    let nonce = token_nonce.lock().unwrap().clone();
                    let issuer = token_issuer.clone();
                    async move {
                        let supplied = headers[header::AUTHORIZATION].to_str().unwrap();
                        let decoded = STANDARD
                            .decode(supplied.strip_prefix("Basic ").unwrap())
                            .unwrap();
                        if decoded != encoded.as_bytes() {
                            return (
                                StatusCode::UNAUTHORIZED,
                                Json(json!({"error":"invalid_client"})),
                            );
                        }
                        let now = firemage_queries::now();
                        let claims = json!({
                            "iss":issuer, "sub":"subject", "aud":client_id,
                            "iat":now, "exp":now+60, "nonce":nonce
                        });
                        let mut header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256);
                        header.kid = Some("test-key".into());
                        let token = jsonwebtoken::encode(
                            &header,
                            &claims,
                            &jsonwebtoken::EncodingKey::from_rsa_pem(include_bytes!(
                                "../test_key.pem"
                            ))
                            .unwrap(),
                        )
                        .unwrap();
                        (StatusCode::OK, Json(json!({"id_token":token})))
                    }
                }),
            );
        let task = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
        let directory = tempfile::tempdir().unwrap();
        let app = app(firemage_config::Server {
            data_dir: Some(directory.path().into()),
            public_url: Some("http://127.0.0.1:9876".into()),
            outbound_private_hosts: Some(vec!["127.0.0.1".into()]),
            oidc_issuer: Some(issuer.clone()),
            oidc_client_id: Some(client_id.into()),
            oidc_client_secret: Some(secret.to_owned().into()),
            ..Default::default()
        })
        .await;
        firemage_queries::add_user_with_issuer(
            &app.runtime.db,
            "federated".into(),
            None,
            false,
            Some("subject".into()),
            Some(issuer),
        )
        .await
        .unwrap();
        let router = crate::router(app);
        let start = send(&router, "GET", "/v1/browser/oidc/start", &[], Value::Null).await;
        assert_eq!(start.status(), StatusCode::SEE_OTHER);
        let url = reqwest::Url::parse(start.headers()[header::LOCATION].to_str().unwrap()).unwrap();
        let params: HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(params["client_id"], client_id);
        *nonce.lock().unwrap() = params["nonce"].clone();
        let cookie = start.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let path = format!(
            "/v1/browser/oidc/callback?state={}&code=valid",
            params["state"]
        );
        let response = send(&router, "GET", &path, &[("cookie", cookie)], Value::Null).await;
        assert_eq!(response.headers()[header::LOCATION], "/");
        let cookie = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .find(|value| value.to_str().unwrap().starts_with("firemage_session="))
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let session = body(
            send(
                &router,
                "GET",
                "/v1/browser/session",
                &[("cookie", cookie)],
                Value::Null,
            )
            .await,
        )
        .await;
        assert_eq!(session["user"]["username"], "federated");
        task.abort();
    }
}

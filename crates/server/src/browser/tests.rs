use crate::{App, router};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;

mod oidc_encoding;
mod oidc_replay;
mod oidc_restart;
mod renewal;

async fn app(config: firemage_config::Server) -> App {
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    firemage_queries::add_user(
        &db,
        "operator".into(),
        Some(firemage_auth::hash_password("test-password-123").unwrap()),
        true,
        None,
    )
    .await
    .unwrap();
    App::new(firemage_runtime::Runtime::new(db, config)).unwrap()
}
async fn send(
    router: &Router,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Value,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    for (key, value) in headers {
        request = request.header(*key, *value);
    }
    router
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap()
}
async fn body(response: axum::response::Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap()).unwrap()
}
#[tokio::test]
async fn password_cookie_csrf_and_revocation() {
    let app = app(firemage_config::Server {
        public_url: Some("https://console.example.test".into()),
        ..Default::default()
    })
    .await;
    let router = router(app);
    let input = json!({"username":"operator", "password":"test-password-123"});
    let rejected = send(
        &router,
        "POST",
        "/v1/browser/login",
        &[("origin", "https://evil.example")],
        input.clone(),
    )
    .await;
    assert_eq!(rejected.status(), StatusCode::FORBIDDEN);
    let response = send(
        &router,
        "POST",
        "/v1/browser/login",
        &[
            ("origin", "https://console.example.test"),
            ("x-forwarded-proto", "http"),
        ],
        input,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .to_string();
    assert!(cookie.starts_with("__Host-firemage_session="));
    assert!(cookie.contains("HttpOnly; SameSite=Strict"));
    assert!(cookie.contains("; Secure"));
    let session = body(response).await;
    assert!(session.get("token").is_none());
    let csrf = session["csrf_token"].as_str().unwrap();
    let cookie = cookie.split(';').next().unwrap();
    // A sibling host can plant only the unprefixed name, which an HTTPS origin never reads.
    let planted = cookie.replacen("__Host-", "", 1);
    let response = send(
        &router,
        "GET",
        "/v1/browser/session",
        &[("cookie", planted.as_str())],
        Value::Null,
    )
    .await;
    assert!(body(response).await["user"].is_null());
    let response = send(
        &router,
        "GET",
        "/v1/browser/session",
        &[("cookie", cookie)],
        Value::Null,
    )
    .await;
    assert_eq!(body(response).await["user"]["username"], "operator");
    let input = json!({"name":"browser-token", "expires_at":firemage_queries::now()+60});
    for headers in [
        vec![("cookie", cookie)],
        vec![
            ("cookie", cookie),
            ("origin", "https://evil.example"),
            ("x-csrf-token", csrf),
        ],
    ] {
        assert_eq!(
            send(&router, "POST", "/v1/apitokens", &headers, input.clone())
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    let headers = [
        ("cookie", cookie),
        ("origin", "https://console.example.test"),
        ("x-csrf-token", csrf),
    ];
    let response = send(&router, "POST", "/v1/apitokens", &headers, input).await;
    assert_eq!(response.status(), StatusCode::OK);
    let token = body(response).await["token"].as_str().unwrap().to_string();
    assert_eq!(
        send(
            &router,
            "GET",
            "/v1/me",
            &[("authorization", &format!("Bearer {token}"))],
            Value::Null
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        send(
            &router,
            "GET",
            "/v1/me",
            &[("cookie", &format!("__Host-firemage_session={token}"))],
            Value::Null
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(&router, "POST", "/v1/browser/logout", &headers, Value::Null)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        send(&router, "GET", "/v1/me", &[("cookie", cookie)], Value::Null)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[test]
fn pending_state_is_one_use() {
    let state = super::BrowserState::default();
    assert!(state.insert("ticket", "nonce".into(), "verifier".into()));
    assert!(state.take("unknown").is_none());
    assert_eq!(state.take("ticket").unwrap().nonce, "nonce");
    assert!(state.take("ticket").is_none());
}

// A flood of unauthenticated starts must never evict a real user's pending login.
#[test]
fn pending_state_flood_refuses_new_starts_instead_of_evicting() {
    let state = super::BrowserState::default();
    assert!(state.insert("victim", "nonce".into(), "verifier".into()));
    let mut refused = 0;
    for index in 0..(super::pending::CAPACITY + 10) {
        if !state.insert(&format!("flood-{index}"), "n".into(), "v".into()) {
            refused += 1;
        }
    }
    assert_eq!(refused, 11);
    assert_eq!(state.take("victim").unwrap().nonce, "nonce");
    // The login budget caps what one window can add, so a full table is never reachable by it.
    assert!(
        super::pending::CAPACITY
            > crate::login::GLOBAL_LIMIT as usize * super::pending::TTL.as_secs() as usize / 60
    );
}

#[tokio::test]
async fn oidc_code_pkce_nonce_binding_and_replay() {
    use axum::{
        Json,
        extract::{Form, State},
        routing::{get, post},
    };
    use base64::Engine;
    use sha2::{Digest, Sha256};
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex},
    };
    #[derive(Clone)]
    struct Provider {
        issuer: String,
        nonce: Arc<Mutex<String>>,
        challenge: Arc<Mutex<String>>,
    }
    async fn exchange(
        State(provider): State<Provider>,
        Form(input): Form<HashMap<String, String>>,
    ) -> Json<Value> {
        assert_eq!(input["grant_type"], "authorization_code");
        assert_eq!(input["client_id"], "browser-client");
        assert_eq!(
            input["redirect_uri"],
            "http://127.0.0.1:9876/v1/browser/oidc/callback"
        );
        assert_eq!(
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(Sha256::digest(input["code_verifier"].as_bytes())),
            *provider.challenge.lock().unwrap()
        );
        let nonce = if input["code"] == "bad-nonce" {
            "wrong".into()
        } else {
            provider.nonce.lock().unwrap().clone()
        };
        let now = firemage_queries::now();
        let mut claims = json!({"iss":provider.issuer,"sub":"stable-subject","aud":"browser-client","iat":now,"exp":now+60,"nonce":nonce});
        match input["code"].as_str() {
            "bad-issuer" => claims["iss"] = json!("https://other.example.test"),
            "bad-audience" => claims["aud"] = json!("other-client"),
            "unknown-subject" => claims["sub"] = json!("unlinked-subject"),
            "expired-token" => claims["exp"] = json!(now - 120),
            "future-token" => {
                claims["nbf"] = json!(now + 300);
                claims["exp"] = json!(now + 600);
            }
            "stale-token" => claims["iat"] = json!(now - 600),
            "multiple-audiences" => claims["aud"] = json!(["browser-client", "other-client"]),
            _ => {}
        }
        let mut header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256);
        header.kid = Some("test-key".into());
        let token = jsonwebtoken::encode(
            &header,
            &claims,
            &jsonwebtoken::EncodingKey::from_rsa_pem(include_bytes!("test_key.pem")).unwrap(),
        )
        .unwrap();
        Json(json!({"id_token":token}))
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let destination = listener.local_addr().unwrap();
    let proxy = crate::tests::oidc_routing::proxy(destination).await;
    let issuer = format!("http://{destination}");
    let provider = Provider {
        issuer: issuer.clone(),
        nonce: Default::default(),
        challenge: Default::default(),
    };
    let mock = Router::new()
        .route("/.well-known/openid-configuration", get(|State(p): State<Provider>| async move { Json(json!({"issuer":p.issuer,"authorization_endpoint":format!("{}/authorize",p.issuer),"token_endpoint":format!("{}/token",p.issuer),"jwks_uri":format!("{}/keys",p.issuer)})) }))
        .route("/keys", get(|| async { Json(serde_json::from_str::<Value>(include_str!("test_jwks.json")).unwrap()) }))
        .route("/token", post(exchange)).with_state(provider.clone());
    let task = tokio::spawn(async move {
        axum::serve(listener, mock).await.unwrap();
    });
    let directory = tempfile::tempdir().unwrap();
    let mut app = app(firemage_config::Server {
        data_dir: Some(directory.path().into()),
        public_url: Some("http://127.0.0.1:9876".into()),
        oidc_issuer: Some(issuer.clone()),
        oidc_client_id: Some("browser-client".into()),
        ..Default::default()
    })
    .await;
    crate::tests::oidc_routing::select_proxy(&mut app, proxy.address).await;
    firemage_queries::add_user_with_issuer(
        &app.runtime.db,
        "federated".into(),
        None,
        false,
        Some("stable-subject".into()),
        Some(issuer),
    )
    .await
    .unwrap();
    let router = router(app);
    let codes = [
        "bad-nonce",
        "bad-issuer",
        "bad-audience",
        "unknown-subject",
        "expired-token",
        "future-token",
        "stale-token",
        "multiple-audiences",
        "good-code",
    ];
    for code in codes {
        let start = send(&router, "GET", "/v1/browser/oidc/start", &[], Value::Null).await;
        assert_eq!(start.status(), StatusCode::SEE_OTHER);
        let url = reqwest::Url::parse(start.headers()[header::LOCATION].to_str().unwrap()).unwrap();
        let params: HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(params["code_challenge_method"], "S256");
        *provider.nonce.lock().unwrap() = params["nonce"].clone();
        *provider.challenge.lock().unwrap() = params["code_challenge"].clone();
        let cookie = start.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let path = format!(
            "/v1/browser/oidc/callback?state={}&code={code}",
            params["state"]
        );
        let unbound = send(&router, "GET", &path, &[], Value::Null).await;
        assert_eq!(unbound.headers()[header::LOCATION], "/?login_error=oidc");
        let response = send(&router, "GET", &path, &[("cookie", cookie)], Value::Null).await;
        if code != "good-code" {
            assert_eq!(response.headers()[header::LOCATION], "/?login_error=oidc");
        } else {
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
            assert_eq!(session["user"]["admin"], false);
        }
        assert_eq!(
            send(&router, "GET", &path, &[("cookie", cookie)], Value::Null)
                .await
                .headers()[header::LOCATION],
            "/?login_error=oidc"
        );
    }
    let requests = proxy.paths.lock().unwrap().clone();
    assert_eq!(requests.len(), codes.len() * 4);
    for requests in requests.as_chunks::<4>().0 {
        assert_eq!(
            requests.as_slice(),
            [
                "GET /.well-known/openid-configuration HTTP/1.1",
                "GET /.well-known/openid-configuration HTTP/1.1",
                "POST /token HTTP/1.1",
                "GET /keys HTTP/1.1"
            ]
        );
    }
    proxy.task.abort();
    task.abort();
}

// A leaked ID token must not mint sessions repeatedly through the CLI exchange.
#[tokio::test]
async fn cli_oidc_exchange_accepts_each_id_token_once() {
    use axum::{Json, routing::get};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let discovery = json!({"issuer":issuer,"authorization_endpoint":format!("{issuer}/authorize"),
        "token_endpoint":format!("{issuer}/token"),"jwks_uri":format!("{issuer}/keys")});
    let mock = Router::new()
        .route(
            "/.well-known/openid-configuration",
            get(move || async move { Json(discovery) }),
        )
        .route(
            "/keys",
            get(|| async {
                Json(serde_json::from_str::<Value>(include_str!("test_jwks.json")).unwrap())
            }),
        );
    let task = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let directory = tempfile::tempdir().unwrap();
    let app = app(firemage_config::Server {
        data_dir: Some(directory.path().into()),
        outbound_private_hosts: Some(vec!["127.0.0.1".into()]),
        oidc_outbound: Some(firemage_config::OidcOutbound {
            owner: None,
            connection: firemage_config::OutboundConnection::direct(),
        }),
        oidc_issuer: Some(issuer.clone()),
        oidc_client_id: Some("cli-client".into()),
        ..Default::default()
    })
    .await;
    firemage_queries::add_user_with_issuer(
        &app.runtime.db,
        "federated".into(),
        None,
        false,
        Some("stable-subject".into()),
        Some(issuer.clone()),
    )
    .await
    .unwrap();
    let router = router(app);
    let now = firemage_queries::now();
    let claims =
        json!({"iss":issuer,"sub":"stable-subject","aud":"cli-client","iat":now,"exp":now+60});
    let mut header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256);
    header.kid = Some("test-key".into());
    let key = jsonwebtoken::EncodingKey::from_rsa_pem(include_bytes!("test_key.pem")).unwrap();
    let token = jsonwebtoken::encode(&header, &claims, &key).unwrap();
    let input = json!({"id_token":token});
    let first = send(&router, "POST", "/v1/auth/oidc", &[], input.clone()).await;
    assert_eq!(first.status(), StatusCode::OK);
    let replay = send(&router, "POST", "/v1/auth/oidc", &[], input).await;
    assert_ne!(replay.status(), StatusCode::OK);
    task.abort();
}

fn enabled_rum(site: &str) -> firemage_config::Rum {
    firemage_config::Rum {
        enabled: true,
        organization: "example-org".into(),
        client_token: "example-token".into(),
        site: site.into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn rum_rides_on_signed_in_sessions_only() {
    let app = app(firemage_config::Server {
        public_url: Some("https://console.example.test".into()),
        rum: Some(enabled_rum("")),
        ..Default::default()
    })
    .await;
    let router = router(app);
    let anonymous = body(send(&router, "GET", "/v1/browser/session", &[], json!({})).await).await;
    assert!(anonymous["user"].is_null());
    assert!(anonymous["rum"].is_null());
    let input = json!({"username":"operator", "password":"test-password-123"});
    let login = send(
        &router,
        "POST",
        "/v1/browser/login",
        &[("origin", "https://console.example.test")],
        input,
    )
    .await;
    assert_eq!(login.status(), StatusCode::OK);
    let session = body(login).await;
    assert!(session["user"].is_object());
    assert_eq!(session["rum"]["organization"], "example-org");
    assert_eq!(session["rum"]["client_token"], "example-token");
    assert_eq!(session["rum"]["site"], "");
    assert_eq!(session["rum"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(session["rum"]["tracing_enabled"], false);
}

#[tokio::test]
async fn rum_is_absent_while_off() {
    let app = app(firemage_config::Server {
        public_url: Some("https://console.example.test".into()),
        ..Default::default()
    })
    .await;
    let input = json!({"username":"operator", "password":"test-password-123"});
    let login = send(
        &router(app),
        "POST",
        "/v1/browser/login",
        &[("origin", "https://console.example.test")],
        input,
    )
    .await;
    assert!(body(login).await["rum"].is_null());
}

#[tokio::test]
async fn a_rum_site_joins_connect_src_and_nothing_else() {
    let policy = |rum: firemage_config::Rum| {
        crate::browser::content_security_policy(&rum)
            .to_str()
            .unwrap()
            .to_owned()
    };
    let neutral = policy(firemage_config::Rum::default());
    assert!(neutral.contains("; connect-src 'self'; "), "{neutral}");
    assert_eq!(policy(enabled_rum("")), neutral);
    let with_site = policy(enabled_rum("rum.example:8443"));
    assert!(
        with_site.contains("; connect-src 'self' https://rum.example:8443; "),
        "{with_site}"
    );
    assert_eq!(with_site.replace(" https://rum.example:8443", ""), neutral);
}

#[tokio::test]
async fn invalid_browser_requests_retain_security_headers() {
    let router = router(app(firemage_config::Server::default()).await);
    let response = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/browser/login")
                .header("origin", "http://127.0.0.1:9876")
                .header("content-type", "application/json")
                .body(Body::from("{"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert!(response.headers().contains_key("content-security-policy"));
}

#[tokio::test]
async fn oidc_rejects_invalid_custom_ca_before_contacting_provider() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("ca.pem");
    std::fs::write(&path, "not a certificate").unwrap();
    let app = app(firemage_config::Server {
        oidc_issuer: Some("https://identity.example.test".into()),
        oidc_client_id: Some("browser-client".into()),
        oidc_ca_cert: Some(path),
        ..Default::default()
    })
    .await;
    let error = crate::oidc::discovery(&app).await.unwrap_err();
    assert!(format!("{error:#}").contains("invalid OIDC CA certificate"));
}

#[tokio::test]
async fn rum_advertises_the_initialized_trace_runtime_without_exposing_export_settings() {
    let mut app = app(firemage_config::Server {
        public_url: Some("https://console.example.test".into()),
        rum: Some(enabled_rum("")),
        ..Default::default()
    })
    .await;
    app.tracing_enabled = true;
    let login = send(
        &router(app),
        "POST",
        "/v1/browser/login",
        &[("origin", "https://console.example.test")],
        json!({"username":"operator","password":"test-password-123"}),
    )
    .await;
    let session = body(login).await;
    assert_eq!(session["rum"]["tracing_enabled"], true);
    assert!(session["rum"].get("headers_file").is_none());
    assert!(session["rum"].get("endpoint").is_none());
}

use super::{app, body, send};
use axum::{Json, Router, http::StatusCode, routing::get};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use openssl::{
    bn::{BigNum, BigNumContext},
    ec::{EcGroup, EcKey},
    nid::Nid,
    pkey::PKey,
};
use serde_json::{Value, json};

// Both signatures verify over the same bytes, without an attacker needing the private key.
fn signed_tokens(claims: &Value) -> (Value, String, String) {
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
    let key = EcKey::generate(&group).unwrap();
    let mut context = BigNumContext::new().unwrap();
    let (mut x, mut y) = (BigNum::new().unwrap(), BigNum::new().unwrap());
    key.public_key()
        .affine_coordinates_gfp(&group, &mut x, &mut y, &mut context)
        .unwrap();
    let jwk = json!({
        "kty":"EC", "crv":"P-256", "alg":"ES256", "use":"sig", "kid":"replay-key",
        "x":URL_SAFE_NO_PAD.encode(x.to_vec_padded(32).unwrap()),
        "y":URL_SAFE_NO_PAD.encode(y.to_vec_padded(32).unwrap())
    });
    let pem = PKey::from_ec_key(key)
        .unwrap()
        .private_key_to_pem_pkcs8()
        .unwrap();
    let mut header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::ES256);
    header.kid = Some("replay-key".into());
    let encoding = jsonwebtoken::EncodingKey::from_ec_pem(&pem).unwrap();
    let token = jsonwebtoken::encode(&header, claims, &encoding).unwrap();
    let (signed, signature) = token.rsplit_once('.').unwrap();
    let mut signature = URL_SAFE_NO_PAD.decode(signature).unwrap();
    assert_eq!(signature.len(), 64);
    let mut order = BigNum::new().unwrap();
    group.order(&mut order, &mut context).unwrap();
    let s = BigNum::from_slice(&signature[32..]).unwrap();
    let mut alternate_s = BigNum::new().unwrap();
    alternate_s.checked_sub(&order, &s).unwrap();
    signature[32..].copy_from_slice(&alternate_s.to_vec_padded(32).unwrap());
    let alternate = format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature));
    assert_ne!(token, alternate);
    (jwk, token, alternate)
}

#[tokio::test]
async fn oidc_exchange_rejects_alternate_valid_es256_signature() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let now = firemage_queries::now();
    let claims = json!({
        "iss":issuer, "sub":"stable-subject", "aud":"cli-client", "iat":now, "exp":now+60
    });
    let (jwk, token, alternate) = signed_tokens(&claims);
    let decoding = jsonwebtoken::DecodingKey::from_jwk(
        &serde_json::from_value::<jsonwebtoken::jwk::Jwk>(jwk.clone()).unwrap(),
    )
    .unwrap();
    let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::ES256);
    validation.set_audience(&["cli-client"]);
    validation.set_issuer(&[&issuer]);
    for candidate in [&token, &alternate] {
        assert_eq!(
            jsonwebtoken::decode::<Value>(candidate, &decoding, &validation)
                .unwrap()
                .claims,
            claims
        );
    }
    let discovery = json!({"issuer":issuer, "jwks_uri":format!("{issuer}/keys")});
    let keys = json!({"keys":[jwk]});
    let mock = Router::new()
        .route(
            "/.well-known/openid-configuration",
            get(move || async move { Json(discovery) }),
        )
        .route("/keys", get(move || async move { Json(keys) }));
    let task = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let directory = tempfile::tempdir().unwrap();
    let app = app(firemage_config::Server {
        data_dir: Some(directory.path().into()),
        outbound_private_hosts: Some(vec!["127.0.0.1".into()]),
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
        Some(issuer),
    )
    .await
    .unwrap();
    let router = crate::router(app);
    let signed = token.rsplit_once('.').unwrap().0;
    let invalid = format!("{signed}.{}", URL_SAFE_NO_PAD.encode([0u8; 64]));
    let rejected = send(
        &router,
        "POST",
        "/v1/auth/oidc",
        &[],
        json!({"id_token":invalid}),
    )
    .await;
    assert_ne!(rejected.status(), StatusCode::OK);
    let first = send(
        &router,
        "POST",
        "/v1/auth/oidc",
        &[],
        json!({"id_token":token}),
    )
    .await;
    assert_eq!(first.status(), StatusCode::OK);
    let replay = send(
        &router,
        "POST",
        "/v1/auth/oidc",
        &[],
        json!({"id_token":alternate}),
    )
    .await;
    assert_eq!(replay.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        body(replay).await["error"],
        "OIDC identity token was already used"
    );
    task.abort();
}

use super::{app, body, send};
use axum::http::{StatusCode, header};
use firemage_orm::credentials;
use sea_orm::{ActiveModelTrait, EntityTrait, Set};
use serde_json::{Value, json};

async fn expiry(db: &sea_orm::DatabaseConnection, id: &str) -> i64 {
    let row = credentials::Entity::find_by_id(id).one(db).await.unwrap();
    row.unwrap().expires_at
}

// A browser mutation slides the session toward its deadline and a read does not; the cookie
// lasts to the deadline, since the server ends an idle session sooner.
#[tokio::test]
async fn a_browser_mutation_renews_the_session_and_a_read_does_not() {
    let app = app(firemage_config::Server {
        public_url: Some("https://console.example.test".into()),
        session_ttl: Some(3600),
        session_max_lifetime: Some(7200),
        ..Default::default()
    })
    .await;
    let db = app.runtime.db.clone();
    let router = crate::router(app);
    let origin = ("origin", "https://console.example.test");
    let login = json!({"username":"operator", "password":"test-password-123"});
    let response = send(&router, "POST", "/v1/browser/login", &[origin], login).await;
    let set_cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(set_cookie.contains("Max-Age=7200;"), "{set_cookie}");
    let cookie = set_cookie.split(';').next().unwrap().to_owned();
    let csrf = body(response).await["csrf_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let session = credentials::Entity::find().one(&db).await.unwrap().unwrap();
    let deadline = session.renewable_until.unwrap();
    assert!(session.expires_at <= deadline - 3600);
    // Most of the idle window has passed.
    let aged = firemage_queries::now() + 100;
    let mut row: credentials::ActiveModel = session.clone().into();
    row.expires_at = Set(aged);
    row.update(&db).await.unwrap();
    let read = send(
        &router,
        "GET",
        "/v1/me",
        &[("cookie", cookie.as_str())],
        Value::Null,
    )
    .await;
    assert_eq!(read.status(), StatusCode::OK);
    assert_eq!(expiry(&db, &session.id).await, aged, "a read renewed");
    let headers = [
        ("cookie", cookie.as_str()),
        origin,
        ("x-csrf-token", csrf.as_str()),
    ];
    let input = json!({"name":"renewal", "expires_at":firemage_queries::now() + 60});
    let write = send(&router, "POST", "/v1/apitokens", &headers, input).await;
    assert_eq!(write.status(), StatusCode::OK);
    let renewed = expiry(&db, &session.id).await;
    assert!(renewed >= aged + 3000 && renewed <= deadline, "{renewed}");
}

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use firemage_wire::*;
use serde_json::{Value, json};
use tower::ServiceExt;

pub struct Fixture {
    pub _dir: tempfile::TempDir,
    pub runtime: firemage_runtime::Runtime,
    pub router: Router,
    pub owner: String,
    pub other: String,
    pub key: String,
    pub vm: String,
    pub owner_token: String,
    pub other_token: String,
}
impl Fixture {
    pub async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
        let hash = firemage_auth::hash_password("test-password-123").unwrap();
        let owner =
            firemage_queries::add_user(&db, "owner".into(), Some(hash.clone()), false, None)
                .await
                .unwrap()
                .id;
        let other = firemage_queries::add_user(&db, "other".into(), Some(hash), true, None)
            .await
            .unwrap()
            .id;
        let key = "11111111-1111-4111-8111-111111111111".to_owned();
        let metadata = IdentityRevision {
            revision: 1,
            format_version: 1,
            algorithm: "ed25519".into(),
            fingerprint: "SHA256:test".into(),
            public_key_digest: "SHA256:canonical".into(),
            unlock_mode: UnlockMode::Managed,
            created_at: firemage_queries::now(),
            certificate: None,
            public_material: vec![],
        };
        firemage_queries::insert_managed_identity(
            &db,
            &owner,
            firemage_queries::NewManagedIdentity {
                id: &key,
                alias: "signing",
                description: "",
                purpose: IdentityPurpose::GitSigning,
                metadata: &metadata,
                ciphertext: "protected-material-must-not-appear".into(),
            },
        )
        .await
        .unwrap();
        let vm = firemage_queries::insert_vm(&db,&owner,"agent",json!({"name":"agent","guest_agent":true,"network":{"network":"test","address":"10.77.1.2","mac":"02:00:00:00:00:02"}}).to_string(),dir.path().join("vm.sock").display().to_string()).await.unwrap().id;
        let runtime = firemage_runtime::Runtime::new(
            db,
            firemage_config::Server {
                data_dir: Some(dir.path().into()),
                asset_dir: Some(dir.path().join("assets")),
                public_url: Some("https://console.example.test".into()),
                credential_workers: Some(firemage_config::CredentialWorkerPolicy {
                    uid: Some(65534),
                    gid: Some(65534),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let router = firemage_server::router(firemage_server::App::new(runtime.clone()).unwrap());
        let owner_token = login(&router, "owner").await;
        let other_token = login(&router, "other").await;
        Self {
            _dir: dir,
            runtime,
            router,
            owner,
            other,
            key,
            vm,
            owner_token,
            other_token,
        }
    }
    pub async fn request(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let headers = token
            .map(|token| vec![("authorization", format!("Bearer {token}"))])
            .unwrap_or_default();
        let response = send(&self.router, method, path, &headers, body.to_string()).await;
        let status = response.status();
        (status, body_value(response).await)
    }
}
async fn login(router: &Router, user: &str) -> String {
    let response = send(
        router,
        "POST",
        "/v1/auth/login",
        &[],
        json!({"username":user,"password":"test-password-123"}).to_string(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    body_value(response).await["token"].as_str().unwrap().into()
}
pub async fn send(
    router: &Router,
    method: &str,
    path: &str,
    headers: &[(&str, String)],
    body: String,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    router
        .clone()
        .oneshot(request.body(Body::from(body)).unwrap())
        .await
        .unwrap()
}
pub async fn body_value(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes)))
}

#![allow(unsafe_code)]
use super::{machine::Machine, vm::Process};
use anyhow::Context;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use firemage_wire::*;
use serde_json::{Value, json};
use std::time::Duration;
use tower::ServiceExt;

pub struct User {
    pub id: String,
    pub token: String,
}
pub struct Fixture {
    pub directory: tempfile::TempDir,
    pub runtime: firemage_runtime::Runtime,
    pub router: Router,
    pub users: Vec<User>,
    pub(super) processes: Vec<Process>,
}
impl Fixture {
    pub async fn new() -> anyhow::Result<Self> {
        let directory = tempfile::tempdir()?;
        let db = firemage_queries::connect("sqlite::memory:").await?;
        let mut ids = Vec::new();
        let hash = firemage_auth::hash_password("fixture-password-123")?;
        for name in ["first", "second"] {
            ids.push(
                firemage_queries::add_user(&db, name.into(), Some(hash.clone()), true, None)
                    .await?
                    .id,
            );
        }
        let runtime = firemage_runtime::Runtime::new(
            db,
            firemage_config::Server {
                data_dir: Some(directory.path().into()),
                asset_dir: Some(directory.path().join("assets")),
                credential_workers: Some(firemage_config::CredentialWorkerPolicy {
                    uid: Some(unsafe { libc::geteuid() }),
                    gid: Some(unsafe { libc::getegid() }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let router = firemage_server::router(firemage_server::App::new(runtime.clone())?);
        let mut users = Vec::new();
        for (id, name) in ids.into_iter().zip(["first", "second"]) {
            let (_, reply) = request(
                &router,
                "POST",
                "/v1/auth/login",
                None,
                json!({"username":name,"password":"fixture-password-123"}),
            )
            .await?;
            users.push(User {
                id,
                token: reply["token"].as_str().context("login token")?.into(),
            });
        }
        Ok(Self {
            directory,
            runtime,
            router,
            users,
            processes: Vec::new(),
        })
    }
    pub async fn api(
        &self,
        user: usize,
        method: &str,
        path: &str,
        body: Value,
    ) -> anyhow::Result<Value> {
        let (status, reply) = self.raw(user, method, path, body).await?;
        anyhow::ensure!(status.is_success(), "{method} {path}: {status}: {reply}");
        Ok(reply)
    }
    pub async fn raw(
        &self,
        user: usize,
        method: &str,
        path: &str,
        body: Value,
    ) -> anyhow::Result<(StatusCode, Value)> {
        request(
            &self.router,
            method,
            path,
            Some(&self.users[user].token),
            body,
        )
        .await
    }
    pub async fn material(
        &self,
        user: usize,
        identity: &ManagedIdentity,
        role: &str,
    ) -> anyhow::Result<Vec<u8>> {
        let asset = identity
            .active
            .public_material
            .iter()
            .find(|asset| asset.role == role)
            .context("public role")?;
        self.runtime
            .assets()
            .file_asset_content(&self.users[user].id, &asset.asset_id)
            .await
    }
    pub async fn private(
        &self,
        user: usize,
        identity: &ManagedIdentity,
    ) -> anyhow::Result<zeroize::Zeroizing<Vec<u8>>> {
        self.runtime
            .secrets()
            .await?
            .open_identity_material(
                &self.users[user].id,
                &identity.id,
                identity.active.revision,
                identity.purpose,
            )
            .await
    }
    pub async fn ready(&self, user: usize, machine: &Machine) -> anyhow::Result<()> {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let reply = self
                    .api(
                        user,
                        "GET",
                        &format!("/v1/vms/{}/identities", machine.id),
                        Value::Null,
                    )
                    .await?;
                if reply["bindings"][0]["status"] == "ready" {
                    return anyhow::Ok(());
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await??;
        Ok(())
    }
    pub async fn shutdown(&self) {
        self.runtime.shutdown_services().await;
        self.runtime.shutdown_egress().await;
    }
}
async fn request(
    router: &Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Value,
) -> anyhow::Result<(StatusCode, Value)> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body.to_string()))?)
        .await?;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 8 * 1024 * 1024).await?;
    let reply =
        serde_json::from_slice(&bytes).unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes)));
    Ok((status, reply))
}

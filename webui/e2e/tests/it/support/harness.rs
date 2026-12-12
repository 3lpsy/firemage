use crate::support::{
    inputs::{screenshot_directory, server_binary},
    oidc::MockProvider,
    process::*,
};
use anyhow::{Context, Result};
use std::{path::PathBuf, time::Duration};
use thirtyfour::prelude::*;

pub const PASSWORD: &str = "browser-test-password-123";
pub struct Harness {
    pub driver: WebDriver,
    pub url: String,
    pub config_path: PathBuf,
    pub token: String,
    pub client: reqwest::Client,
    pub(crate) name: String,
    pub(crate) screenshots: PathBuf,
    _processes: Processes,
    _directory: tempfile::TempDir,
    _provider: Option<MockProvider>,
}
impl Harness {
    pub fn asset(&self, name: &str) -> String {
        self._directory
            .path()
            .join("assets")
            .join(name)
            .display()
            .to_string()
    }
    pub async fn new(name: &str) -> Result<Self> {
        Self::new_mode(name, false, false, false, false).await
    }
    pub async fn oidc(name: &str) -> Result<Self> {
        Self::new_mode(name, true, false, false, false).await
    }
    pub async fn oidc_confidential(name: &str) -> Result<Self> {
        Self::new_mode(name, true, true, false, false).await
    }
    pub async fn mounts(name: &str) -> Result<Self> {
        Self::new_mode(name, false, false, true, false).await
    }
    pub async fn unix_tunnels(name: &str) -> Result<Self> {
        Self::new_mode(name, false, false, false, true).await
    }
    pub fn mount_directory(&self) -> String {
        self._directory
            .path()
            .join("mount-source")
            .display()
            .to_string()
    }
    pub fn vm_directory(&self, id: &str) -> PathBuf {
        self._directory.path().join("data/vms").join(id)
    }
    async fn new_mode(
        name: &str,
        with_oidc: bool,
        confidential: bool,
        mounts: bool,
        unix_tunnels: bool,
    ) -> Result<Self> {
        let binary = server_binary()?;
        anyhow::ensure!(
            binary.is_absolute() && binary.is_file(),
            "FIREMAGE_E2E_BINARY must name an existing absolute executable"
        );
        let screenshots = screenshot_directory();
        std::fs::create_dir_all(&screenshots)?;
        let screenshots = screenshots.canonicalize()?;
        let results = screenshots
            .parent()
            .context("screenshot directory needs a parent")?;
        let directory = tempfile::Builder::new().prefix("fm-e2e-").tempdir()?;
        let data = directory.path().join("data");
        std::fs::create_dir(&data)?;
        let assets = directory.path().join("assets");
        std::fs::create_dir(&assets)?;
        let kernels = directory.path().join("kernels");
        std::fs::create_dir(&kernels)?;
        for name in ["vmlinux", "kernel"] {
            std::fs::write(kernels.join(name), b"browser kernel fixture")?;
        }
        let mount_root = directory.path().join("mount-source");
        std::fs::create_dir(&mount_root)?;
        let mount_identity = std::fs::metadata(&mount_root)?;
        let mount_uid = std::os::unix::fs::MetadataExt::uid(&mount_identity);
        let mount_gid = std::os::unix::fs::MetadataExt::gid(&mount_identity);
        let mount_uid = if mount_uid == 0 { 65534 } else { mount_uid };
        let mount_gid = if mount_gid == 0 { 65534 } else { mount_gid };
        if mounts {
            std::os::unix::fs::chown(&mount_root, Some(mount_uid), Some(mount_gid))?;
        }
        let db_url = crate::support::database::create(&data).await?;
        let server_port = free_port()?;
        let url = format!("http://127.0.0.1:{server_port}");
        let client_secret = confidential.then(|| "fixture-confidential-secret".to_owned());
        let provider = if with_oidc {
            Some(MockProvider::new(directory.path(), &url, client_secret.clone()).await?)
        } else {
            None
        };
        if let Some(provider) = &provider {
            let db = firemage_queries::connect(&db_url).await?;
            firemage_queries::add_user_with_issuer(
                &db,
                "federated".into(),
                None,
                false,
                Some("linked-subject".into()),
                Some(provider.issuer.clone()),
            )
            .await?;
            db.close().await?;
        }
        let unix_grants = if unix_tunnels {
            let db = firemage_queries::connect(&db_url).await?;
            let owner = firemage_queries::user_by_name(&db, "admin")
                .await?
                .context("fixture administrator")?
                .id;
            db.close().await?;
            Some(serde_json::from_value(serde_json::json!([
                {"name":"device-service", "path":directory.path().join("device-service.sock"),
                 "owners":[owner], "uid":mount_uid, "gid":mount_gid, "peer_uid":0},
                {"name":"other-owner", "path":directory.path().join("other-owner.sock"),
                 "owners":["11111111-1111-4111-8111-111111111111"], "uid":mount_uid, "gid":mount_gid, "peer_uid":0}
            ]))?)
        } else {
            None
        };
        let config = firemage_config::Config {
            server: firemage_config::Server {
                oidc_issuer: provider.as_ref().map(|p| p.issuer.clone()),
                oidc_outbound: provider.as_ref().map(|_| firemage_config::OidcOutbound {
                    connection: firemage_config::OutboundConnection::direct(),
                    owner: None,
                }),
                outbound_private_hosts: provider.as_ref().map(|_| vec!["127.0.0.1".into()]),
                oidc_client_secret: client_secret.map(Into::into),
                oidc_client_id: provider.as_ref().map(|_| "browser-client".into()),
                oidc_ca_cert: provider.as_ref().map(|p| p.ca_cert.clone()),
                listen: Some(format!("127.0.0.1:{server_port}")),
                public_url: Some(url.clone()),
                database: Some(db_url),
                data_dir: Some(data),
                firecracker: Some(directory.path().join("intentionally-missing-firecracker")),
                local_asset_roots: Some(vec![assets]),
                kernel_dir: Some(kernels),
                asset_dir: Some(directory.path().join("file-assets")),
                session_ttl: Some(600),
                rum: (name == "rum").then(|| firemage_config::Rum {
                    enabled: true,
                    organization: "example-org".into(),
                    client_token: "example-token".into(),
                    env: "test".into(),
                    ..Default::default()
                }),
                unix_tunnel_grants: unix_grants,
                service_map_policy: (name == "ipv6").then(|| serde_json::from_value(serde_json::json!({
                    "enabled": true, "worker_uid": mount_uid, "worker_gid": mount_gid,
                    "worker_limits": {"require_cgroup": false},
                    "grants": [{"addresses": ["::1/128"], "ports": [{"first": 8080, "last": 8080}], "modes": ["tcp"]}]
                }))).transpose()?,
                mount_policy: mounts.then(|| firemage_config::MountHostPolicy {
                    allow_remote: true,
                    worker_uid: Some(mount_uid),
                    worker_gid: Some(mount_gid),
                    roots: vec![firemage_config::MountRootGrant {
                        path: mount_root,
                        uid: mount_uid,
                        gid: mount_gid,
                    }],
                    object_storage: vec![firemage_config::MountStorageGrant {
                        endpoint: "http://127.0.0.1:9".into(),
                        bucket: "browser-fixture".into(),
                        prefix: "mounts".into(),
                        allow_http: true,
                        allow_private: true,
                        allow_uncoordinated_writes: true,
                        require_proxy: false,
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        };
        let config_path = directory.path().join("config.toml");
        std::fs::write(&config_path, toml::to_string(&config)?)?;
        let mut command = guarded(binary);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("FIREMAGE_") {
                command.env_remove(key);
            }
        }
        command
            .args(["--config"])
            .arg(&config_path)
            .arg("serve")
            .current_dir(directory.path());
        let mut processes = Processes(vec![logged(
            &mut command,
            results.join(format!("{name}-server.log")),
        )?]);
        // A debug server on a loaded runner can hold a VM update past 5 s; never retry writes.
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()?;
        ready(&client, &format!("{url}/health"), &mut processes.0[0]).await?;
        let auth: serde_json::Value = client
            .post(format!("{url}/v1/auth/login"))
            .json(&serde_json::json!({"username":"admin","password":PASSWORD}))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let token = auth["token"]
            .as_str()
            .context("fixture administrator login")?
            .to_owned();
        let driver = crate::support::browser::start(
            &client,
            &mut processes,
            results,
            &directory.path().join("browser-profile"),
            name,
            with_oidc,
        )
        .await?;
        driver.set_window_rect(0, 0, 1440, 1000).await?;
        driver.goto(&url).await?;
        Ok(Self {
            driver,
            url,
            config_path,
            token,
            client,
            name: name.into(),
            screenshots,
            _processes: processes,
            _provider: provider,
            _directory: directory,
        })
    }
    pub async fn api(&self, path: &str) -> Result<serde_json::Value> {
        Ok(self
            .client
            .get(format!("{}{path}", self.url))
            .bearer_auth(&self.token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }
    pub async fn guarded(future: impl std::future::Future<Output = Result<()>>) -> Result<()> {
        use futures_util::FutureExt;
        match std::panic::AssertUnwindSafe(future).catch_unwind().await {
            Ok(result) => result,
            Err(panic) => {
                let message = panic
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| panic.downcast_ref::<&str>().copied())
                    .unwrap_or("unknown panic");
                anyhow::bail!("browser journey panicked: {message}")
            }
        }
    }
    pub fn oidc_callback(&self) -> Result<String> {
        self._provider
            .as_ref()
            .and_then(|provider| provider.last_callback.lock().ok()?.clone())
            .context("OIDC provider has no completed callback")
    }
    pub async fn complete(self, result: Result<()>) -> Result<()> {
        let suffix = if result.is_ok() { "passed" } else { "failure" };
        let evidence = self.screenshot(suffix).await;
        if result.is_err()
            && let Some(results) = self.screenshots.parent()
            && let Ok(source) = self.driver.source().await
        {
            let _ = std::fs::write(results.join(format!("{}-failure.html", self.name)), source);
        }
        let quit = self.driver.clone().quit().await;
        result?;
        evidence?;
        quit?;
        Ok(())
    }
}

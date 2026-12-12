use firemage_credentials::{ProviderSource, Resolver};
use firemage_mount_storage::{S3Storage, StorageGrant};
use firemage_mount_types::{Entry, EntryKind, Limits, RelativePath, S3Backend};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    net::TcpListener,
    os::unix::fs::PermissionsExt,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

struct Fixture {
    process: Child,
    directory: tempfile::TempDir,
    endpoint: String,
    secrets: Arc<Secrets>,
}
struct Secrets {
    access: String,
    secret: String,
}
#[async_trait::async_trait]
impl firemage_request_signing::SecretResolver for Secrets {
    async fn resolve(
        &self,
        name: &str,
    ) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        match name {
            "access" => Ok(self.access.clone().into()),
            "secret" => Ok(self.secret.clone().into()),
            _ => anyhow::bail!("unknown fixture credential"),
        }
    }
}
impl Fixture {
    fn start() -> anyhow::Result<Self> {
        let binary = std::env::var_os("FIREMAGE_TEST_GARAGE_BIN")
            .ok_or_else(|| anyhow::anyhow!("set FIREMAGE_TEST_GARAGE_BIN to Garage 2.3.0"))?;
        let directory = tempfile::tempdir()?;
        let rpc = TcpListener::bind("127.0.0.1:0")?;
        let api = TcpListener::bind("127.0.0.1:0")?;
        let rpc_address = rpc.local_addr()?;
        let api_address = api.local_addr()?;
        let secrets = Arc::new(Secrets {
            access: format!("GK{}", uuid::Uuid::new_v4().simple()),
            secret: format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            ),
        });
        let rpc_secret = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let config = directory.path().join("garage.toml");
        fs::write(
            &config,
            format!(
                "metadata_dir = {:?}\ndata_dir = {:?}\ndb_engine = \"sqlite\"\nreplication_factor = 1\nrpc_bind_addr = \"{rpc_address}\"\nrpc_public_addr = \"{rpc_address}\"\nrpc_secret = \"{rpc_secret}\"\n[s3_api]\ns3_region = \"garage\"\napi_bind_addr = \"{api_address}\"\n",
                directory.path().join("metadata"),
                directory.path().join("data"),
            ),
        )?;
        fs::set_permissions(&config, fs::Permissions::from_mode(0o600))?;
        let log = fs::File::create(directory.path().join("garage.log"))?;
        drop((rpc, api));
        let process = Command::new(binary)
            .arg("-c")
            .arg(config)
            .args(["server", "--single-node", "--default-bucket"])
            .env("GARAGE_DEFAULT_ACCESS_KEY", &secrets.access)
            .env("GARAGE_DEFAULT_SECRET_KEY", &secrets.secret)
            .env("GARAGE_DEFAULT_BUCKET", "files")
            .env("RUST_LOG", "warn")
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .spawn()?;
        Ok(Self {
            process,
            directory,
            endpoint: format!("http://{api_address}"),
            secrets,
        })
    }
    async fn storage(&mut self) -> anyhow::Result<S3Storage> {
        let grant = StorageGrant {
            include: firemage_mount_types::default_include_patterns(),
            mount_id: uuid::Uuid::new_v4().to_string(),
            epoch: 1,
            backend: S3Backend::Garage,
            endpoint: self.endpoint.clone(),
            region: "garage".into(),
            bucket: "files".into(),
            prefix: "shared".into(),
            provider: ProviderSource::StoredAws {
                access_key_secret: "access".into(),
                secret_key_secret: "secret".into(),
                session_token_secret: None,
            },
            limits: Limits::default(),
            ignore: Vec::new(),
            allow_http: true,
            allow_private: true,
            allow_uncoordinated_writes: true,
        };
        let storage = S3Storage::new(
            grant,
            Default::default(),
            Arc::new(Resolver::new(BTreeMap::new())?),
            self.secrets.clone(),
        )
        .await?;
        let deadline = Instant::now() + Duration::from_secs(40);
        loop {
            if let Some(status) = self.process.try_wait()? {
                anyhow::bail!(
                    "Garage fixture exited ({status}); private log: {}",
                    self.directory.path().join("garage.log").display()
                );
            }
            match storage.ensure_namespace().await {
                Ok(()) => return Ok(storage),
                Err(error) if Instant::now() >= deadline => {
                    return Err(error.context("Garage fixture startup"));
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
fn file(data: &[u8]) -> Entry {
    Entry {
        kind: EntryKind::File {
            size: data.len() as u64,
            digest: Sha256::digest(data).into(),
        },
        mode: 0o644,
        xattrs: BTreeMap::new(),
        hardlink: None,
        modified_ns: None,
    }
}

// Starts an isolated loopback server with disposable credentials, never a configured endpoint.
#[tokio::test]
#[ignore = "requires FIREMAGE_TEST_GARAGE_BIN pointing to Garage 2.3.0"]
async fn garage_signed_objects_metadata_multipart_and_conditions() -> anyhow::Result<()> {
    let mut fixture = Fixture::start()?;
    let mut storage = fixture.storage().await?;
    let capabilities = storage.verify_capabilities().await?;
    eprintln!(
        "Garage conditional capabilities: {}",
        serde_json::to_string(&capabilities)?
    );
    if !capabilities.conditional_put {
        let mut grant = storage.grant().clone();
        grant.allow_uncoordinated_writes = false;
        let mut strict = S3Storage::new(
            grant,
            Default::default(),
            Arc::new(Resolver::new(BTreeMap::new())?),
            fixture.secrets.clone(),
        )
        .await?;
        strict.verify_capabilities().await?;
        let denied = RelativePath::new(b"strict-write".as_slice()).unwrap();
        assert!(
            strict
                .apply(&denied, None, &file(b"denied"), &mut b"denied".as_slice())
                .await
                .is_err()
        );
        assert!(!storage.scan().await?.contains_key(&denied));
    }
    let path = RelativePath::new("dir/space %é".as_bytes()).unwrap();
    let first = file(b"first");
    storage
        .apply(&path, None, &first, &mut b"first".as_slice())
        .await?;
    assert_eq!(storage.scan().await?.get(&path), Some(&first));
    let second = file(b"second");
    storage
        .apply(&path, Some(&first), &second, &mut b"second".as_slice())
        .await?;
    assert!(
        storage
            .apply(&path, Some(&first), &first, &mut b"first".as_slice())
            .await
            .is_err()
    );
    let mut bytes = Vec::new();
    storage.read_range(&path, &second, 1, 3, &mut bytes).await?;
    assert_eq!(bytes, b"eco");
    let large_path = RelativePath::new(b"large".as_slice()).unwrap();
    let data = vec![0x53; 9 * 1024 * 1024];
    let mut large = file(&data);
    large.xattrs.insert("user.comment".into(), vec![b'x'; 4096]);
    storage
        .apply(&large_path, None, &large, &mut data.as_slice())
        .await?;
    assert_eq!(storage.scan().await?.get(&large_path), Some(&large));
    bytes.clear();
    storage.read(&large_path, &large, &mut bytes).await?;
    assert_eq!(bytes, data);
    storage.recover_uploads().await?;
    let link_path = RelativePath::new(b"link".as_slice()).unwrap();
    let link = Entry {
        kind: EntryKind::Symlink {
            target: vec!["component"; 50].join("/").into_bytes(),
        },
        mode: 0o777,
        xattrs: BTreeMap::new(),
        hardlink: None,
        modified_ns: None,
    };
    storage
        .apply(&link_path, None, &link, &mut std::io::empty())
        .await?;
    assert_eq!(storage.scan().await?.get(&link_path), Some(&link));
    storage.remove(&path, &second).await?;
    storage.remove(&large_path, &large).await?;
    storage.remove(&link_path, &link).await?;
    assert!(storage.scan().await?.is_empty());
    Ok(())
}

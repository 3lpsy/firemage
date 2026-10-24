use crate::config::Config;
use firemage_credentials::{AwsCredentials, ProviderSource, Resolver};
use firemage_mount_storage::{RequestAuthorizer, S3Endpoint, S3Storage, StorageGrant};
use firemage_mount_sync::Endpoint;
use firemage_mount_types::S3Backend;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const MOUNT_ID: &str = "00000000-0000-4000-8000-000000000001";

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub endpoint: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    #[serde(skip)]
    revoked: Arc<AtomicBool>,
}

impl Source {
    pub fn ensure_valid(&self) -> io::Result<()> {
        if self.endpoint.len() > 256 {
            return Err(io::Error::other("benchmark object endpoint is too long"));
        }
        let endpoint = url::Url::parse(&self.endpoint).map_err(io::Error::other)?;
        let is_loopback = match endpoint.host() {
            Some(url::Host::Ipv4(address)) => address.is_loopback(),
            Some(url::Host::Ipv6(address)) => address.is_loopback(),
            _ => false,
        };
        if !is_loopback
            || endpoint.scheme() != "http"
            || !endpoint.port().is_some_and(|port| port != 0)
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
            || endpoint.path() != "/"
        {
            return Err(io::Error::other(
                "benchmark object endpoint requires numeric loopback HTTP and a non-default port",
            ));
        }
        if self.bucket.is_empty()
            || self.bucket.len() > 63
            || !self
                .bucket
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-".contains(&byte))
            || matches!(self.bucket.as_str(), "." | "..")
        {
            return Err(io::Error::other("invalid benchmark object bucket"));
        }
        self.credentials().ensure_valid().map_err(io::Error::other)
    }

    pub fn set_revoked(&self, revoked: bool) {
        self.revoked.store(revoked, Ordering::Release);
    }

    pub fn revocation(&self) -> Arc<AtomicBool> {
        self.revoked.clone()
    }

    fn credentials(&self) -> AwsCredentials {
        AwsCredentials {
            access_key: self.access_key.clone(),
            secret_key: self.secret_key.clone(),
            session_token: None,
            expires_at: None,
        }
    }

    fn grant(&self, config: &Config) -> StorageGrant {
        StorageGrant {
            mount_id: MOUNT_ID.into(),
            epoch: 1,
            backend: S3Backend::Garage,
            endpoint: self.endpoint.clone(),
            region: "garage".into(),
            bucket: self.bucket.clone(),
            prefix: String::new(),
            provider: ProviderSource::StoredAws {
                access_key_secret: "access-key".into(),
                secret_key_secret: "secret-key".into(),
                session_token_secret: None,
            },
            limits: config.limits.clone(),
            ignore: config.ignore.clone(),
            include: config.include.clone(),
            allow_http: true,
            allow_private: true,
            allow_uncoordinated_writes: false,
        }
    }
}

struct Authorization(Arc<AtomicBool>);

#[async_trait::async_trait]
impl RequestAuthorizer for Authorization {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.is_revoked(), "benchmark object source revoked");
        Ok(())
    }

    fn is_revoked(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Initialize namespace and conditional-operation checks outside timed sync commands.
pub fn open(config: &Config) -> io::Result<Box<dyn Endpoint>> {
    let source = config
        .object_source
        .as_ref()
        .ok_or_else(|| io::Error::other("S3 benchmark requires object_source"))?;
    source.ensure_valid()?;
    let grant = source.grant(config);
    grant.ensure_valid().map_err(io::Error::other)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let storage = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(30), async {
            let resolver = Arc::new(Resolver::new(BTreeMap::new())?);
            let mut storage = S3Storage::new(
                grant,
                Default::default(),
                resolver,
                Arc::new(source.credentials()),
            )
            .await?
            .with_authorizer(Arc::new(Authorization(source.revocation())));
            storage.ensure_namespace().await?;
            let capabilities = storage.verify_capabilities().await?;
            anyhow::ensure!(
                capabilities.conditional_put
                    && capabilities.conditional_delete
                    && capabilities.conditional_complete,
                "benchmark object source lacks required conditional operations"
            );
            storage.recover_uploads().await?;
            Ok::<_, anyhow::Error>(storage)
        })
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "object source setup timed out"))?
        .map_err(io::Error::other)
    })?;
    drop(runtime);
    Ok(Box::new(S3Endpoint::new(storage)?))
}

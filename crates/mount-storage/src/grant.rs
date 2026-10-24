use firemage_credentials::ProviderSource;
use firemage_mount_types::{Limits, RelativePath, S3Backend};
use serde::{Deserialize, Serialize};

pub(crate) const PRIVATE: &str = ".firemage-mount";

/// Constructed by the trusted parent after catalog ownership and host-policy checks.
#[derive(Clone, Debug)]
pub struct StorageGrant {
    pub mount_id: String,
    pub epoch: u64,
    pub backend: S3Backend,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub provider: ProviderSource,
    pub limits: Limits,
    pub ignore: Vec<String>,
    pub include: Vec<String>,
    pub allow_http: bool,
    pub allow_private: bool,
    pub allow_uncoordinated_writes: bool,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Capabilities {
    pub conditional_put: bool,
    pub conditional_delete: bool,
    pub conditional_complete: bool,
}
impl StorageGrant {
    pub fn ensure_valid(&self) -> anyhow::Result<()> {
        self.provider.ensure_valid().map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            self.provider.is_aws_provider(),
            "object storage requires an AWS credential provider"
        );
        self.limits.ensure_valid().map_err(anyhow::Error::msg)?;
        firemage_mount_sync::FilterRules::new(&self.include, &self.ignore)?;
        let endpoint =
            url::Url::parse(&self.endpoint).map_err(|_| anyhow::anyhow!("invalid S3 endpoint"))?;
        anyhow::ensure!(
            endpoint.scheme() == "https" || self.allow_http && endpoint.scheme() == "http",
            "S3 endpoint requires HTTPS"
        );
        anyhow::ensure!(
            endpoint.host_str().is_some()
                && endpoint.username().is_empty()
                && endpoint.password().is_none()
                && endpoint.query().is_none()
                && endpoint.fragment().is_none()
                && endpoint.path() == "/",
            "invalid S3 endpoint"
        );
        anyhow::ensure!(
            uuid::Uuid::parse_str(&self.mount_id).is_ok() && self.epoch > 0,
            "invalid storage grant identity"
        );
        anyhow::ensure!(
            !self.region.is_empty()
                && self.region.len() <= 64
                && self
                    .region
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "invalid S3 region"
        );
        anyhow::ensure!(
            !self.bucket.is_empty()
                && self.bucket.len() <= 63
                && self
                    .bucket
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
                && self.bucket != "."
                && self.bucket != "..",
            "invalid S3 bucket"
        );
        if !self.prefix.is_empty() {
            RelativePath::new(self.prefix.trim_end_matches('/').as_bytes())
                .map_err(anyhow::Error::msg)?;
        }
        anyhow::ensure!(
            !self.prefix.split('/').any(|p| p == PRIVATE),
            "reserved S3 prefix"
        );
        Ok(())
    }
    pub(crate) fn key(&self, path: &RelativePath) -> anyhow::Result<String> {
        let path = std::str::from_utf8(path.as_bytes())
            .map_err(|_| anyhow::anyhow!("S3 object names require UTF-8"))?;
        anyhow::ensure!(
            path.split('/').all(|p| p != PRIVATE),
            "reserved mount namespace"
        );
        let key = format!("{}{}", self.root_prefix(), path);
        anyhow::ensure!(key.len() <= 1024, "S3 object key too long");
        Ok(key)
    }
    pub(crate) fn root_prefix(&self) -> String {
        if self.prefix.is_empty() {
            String::new()
        } else {
            format!("{}/", self.prefix.trim_end_matches('/'))
        }
    }
    pub(crate) fn private_key(&self, suffix: &str) -> String {
        format!("{}{PRIVATE}/{}/{suffix}", self.root_prefix(), self.mount_id)
    }
    pub(crate) fn url(&self, key: &str) -> anyhow::Result<url::Url> {
        anyhow::ensure!(
            key.is_empty() || key.starts_with(&self.root_prefix()),
            "object key outside mount"
        );
        let mut url = url::Url::parse(&self.endpoint)?;
        let mut segments = url
            .path_segments_mut()
            .map_err(|_| anyhow::anyhow!("invalid S3 endpoint"))?;
        segments.pop_if_empty().push(&self.bucket);
        if !key.is_empty() {
            for part in key.split('/') {
                segments.push(part);
            }
        }
        drop(segments);
        Ok(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn grant() -> StorageGrant {
        StorageGrant {
            include: firemage_mount_types::default_include_patterns(),
            mount_id: uuid::Uuid::new_v4().to_string(),
            epoch: 1,
            backend: S3Backend::Garage,
            endpoint: "https://storage.example".into(),
            region: "garage".into(),
            bucket: "files".into(),
            prefix: "shared".into(),
            provider: ProviderSource::StoredAws {
                access_key_secret: "key".into(),
                secret_key_secret: "secret".into(),
                session_token_secret: None,
            },
            limits: Limits::default(),
            ignore: Vec::new(),
            allow_private: false,
            allow_http: false,
            allow_uncoordinated_writes: false,
        }
    }
    #[test]
    fn object_paths_preserve_encoded_characters() {
        let grant = grant();
        grant.ensure_valid().unwrap();
        let key = grant
            .key(&RelativePath::new("space %/é".as_bytes()).unwrap())
            .unwrap();
        assert_eq!(
            grant.url(&key).unwrap().as_str(),
            "https://storage.example/files/shared/space%20%25/%C3%A9"
        );
        assert!(
            grant
                .key(&RelativePath::new(b".firemage-mount/secret".as_slice()).unwrap())
                .is_err()
        );
        assert!(grant.url("shared-elsewhere/file").is_err());
    }
}

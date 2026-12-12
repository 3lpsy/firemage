use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MountHostPolicy {
    pub roots: Vec<MountRootGrant>,
    pub object_storage: Vec<MountStorageGrant>,
    pub metadata_profiles: BTreeMap<String, MountMetadataGrant>,
    pub allow_remote: bool,
    pub worker_uid: Option<u32>,
    pub worker_gid: Option<u32>,
    pub worker_address_space_mib: Option<u64>,
    pub audit_interval_seconds: Option<u64>,
    pub limits: firemage_wire::MountLimits,
    pub max_mounts: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountRootGrant {
    pub path: PathBuf,
    pub uid: u32,
    pub gid: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountStorageGrant {
    pub endpoint: String,
    pub bucket: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub allow_private: bool,
    #[serde(default)]
    pub allow_http: bool,
    #[serde(default)]
    pub allow_uncoordinated_writes: bool,
    #[serde(default)]
    pub require_proxy: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountMetadataGrant {
    pub profile: firemage_credentials_types::MetadataProfile,
    pub owners: Vec<String>,
}

impl MountHostPolicy {
    pub fn validate(&self) -> anyhow::Result<()> {
        self.limits
            .ensure_valid()
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        firemage_errors::ensure_valid!(
            (512..=65536).contains(&self.worker_address_space_mib()),
            "mount worker address-space limit must be 512..65536 MiB"
        );
        if let Some(seconds) = self.audit_interval_seconds {
            firemage_wire::mount_audit_interval(seconds)
                .map_err(|error| firemage_errors::invalid!("{error}"))?;
        }
        firemage_errors::ensure_valid!(
            self.worker_uid.is_some() == self.worker_gid.is_some()
                && self.worker_uid != Some(0)
                && self.worker_gid != Some(0),
            "mount worker identity needs non-root uid and gid"
        );
        firemage_errors::ensure_valid!(
            self.roots.len() <= 256
                && self.object_storage.len() <= 256
                && self.metadata_profiles.len() <= 64,
            "too many mount host grants"
        );
        firemage_errors::ensure_valid!(self.max_mounts <= 4096, "mount count limit exceeds 4096");
        for root in &self.roots {
            firemage_errors::ensure_valid!(
                root.path.is_absolute() && root.path != std::path::Path::new("/"),
                "mount root must be an absolute non-root directory"
            );
            firemage_errors::ensure_valid!(
                root.uid > 0 && root.gid > 0,
                "mount worker requires non-root uid and gid"
            );
        }
        for grant in &self.object_storage {
            let endpoint = url::Url::parse(&grant.endpoint)?;
            firemage_errors::ensure_valid!(
                (endpoint.scheme() == "https" || (grant.allow_http && endpoint.scheme() == "http"))
                    && endpoint.host_str().is_some()
                    && endpoint.username().is_empty()
                    && endpoint.password().is_none()
                    && endpoint.query().is_none()
                    && endpoint.fragment().is_none()
                    && endpoint.path() == "/",
                "object storage grants require an HTTPS origin without credentials"
            );
            firemage_errors::ensure_valid!(
                !grant.bucket.is_empty()
                    && !grant.bucket.contains('/')
                    && grant.bucket.len() <= 255,
                "invalid object storage bucket grant"
            );
            firemage_errors::ensure_valid!(
                !grant.prefix.starts_with('/')
                    && !grant.prefix.split('/').any(|p| p == "." || p == "..")
                    && !grant.prefix.contains('\0'),
                "invalid object storage prefix grant"
            );
        }
        for (name, grant) in &self.metadata_profiles {
            firemage_wire::ensure_name(name)?;
            grant
                .profile
                .ensure_valid()
                .map_err(|error| firemage_errors::invalid!("{error}"))?;
            for owner in &grant.owners {
                firemage_wire::ensure_asset_id(owner)?;
            }
        }
        Ok(())
    }
    pub fn worker_address_space_mib(&self) -> u64 {
        self.worker_address_space_mib.unwrap_or(2048)
    }
    /// How often a watched directory re-hashes every file; see `DEFAULT_AUDIT_INTERVAL`.
    pub fn audit_interval(&self) -> std::time::Duration {
        self.audit_interval_seconds
            .and_then(|seconds| firemage_wire::mount_audit_interval(seconds).ok())
            .unwrap_or(firemage_wire::DEFAULT_MOUNT_AUDIT_INTERVAL)
    }
    pub fn mount_limit(&self) -> usize {
        if self.max_mounts == 0 {
            128
        } else {
            self.max_mounts
        }
    }
}

#[cfg(test)]
mod tests;

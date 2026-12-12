use serde::{Deserialize, Serialize};

pub const MAX_OCI_DISK_MIB: u64 = 65536;

/// Registry credentials stay in the owner's vault; VM documents carry references only.
#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryAccess {
    pub auth: Option<RegistryAuth>,
    pub token_realm: Option<String>,
    pub ca_secret: Option<String>,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum RegistryAuth {
    Basic {
        username: String,
        password_secret: String,
    },
    Bearer {
        token_secret: String,
    },
}

impl RegistryAccess {
    pub fn validate(&self) -> anyhow::Result<()> {
        if let Some(RegistryAuth::Basic { username, .. }) = &self.auth {
            firemage_errors::ensure_valid!(
                !username.is_empty()
                    && username.len() <= 256
                    && username.bytes().all(|b| b.is_ascii_graphic() && b != b':'),
                "registry username must contain 1-256 printable ASCII bytes without colons"
            );
        }
        for name in self.secret_names() {
            crate::ensure_name(name)?;
        }
        if let Some(realm) = &self.token_realm {
            firemage_errors::ensure_valid!(
                realm.len() <= 2048 && !realm.chars().any(|c| c.is_whitespace() || c.is_control()),
                "registry token realm is invalid or exceeds 2048 bytes"
            );
            let url = url::Url::parse(realm)
                .map_err(|_| firemage_errors::invalid!("invalid registry token realm"))?;
            firemage_errors::ensure_valid!(
                url.scheme() == "https"
                    && url.host_str().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none(),
                "registry token realm must be HTTPS without credentials, query or fragment"
            );
        }
        Ok(())
    }

    pub fn secret_names(&self) -> Vec<&str> {
        let mut names = Vec::new();
        match &self.auth {
            Some(RegistryAuth::Basic {
                password_secret, ..
            }) => names.push(password_secret.as_str()),
            Some(RegistryAuth::Bearer { token_secret }) => names.push(token_secret.as_str()),
            None => {}
        }
        names.extend(self.ca_secret.as_deref());
        names
    }

    pub fn is_anonymous(&self) -> bool {
        self.auth.is_none() && self.ca_secret.is_none() && self.token_realm.is_none()
    }
}

impl crate::VmSpec {
    /// Pull credentials affect the next fetch, while the remaining OCI settings identify the disk.
    pub fn is_rootfs_auth_edit(&self, next: &Self) -> bool {
        if self.rootfs == next.rootfs
            || self.kind().is_job()
            || next.kind().is_job()
            || !self.is_managed_oci()
            || !next.is_managed_oci()
        {
            return false;
        }
        let (Some(mut previous), Some(mut candidate)) = (self.rootfs.clone(), next.rootfs.clone())
        else {
            return false;
        };
        take_registry_auth(&mut previous) != take_registry_auth(&mut candidate)
            && previous == candidate
    }
}

fn take_registry_auth(asset: &mut crate::Asset) -> Option<RegistryAuth> {
    let crate::Asset::Oci { registry, .. } = asset else {
        return None;
    };
    let access = registry.as_mut()?;
    let auth = access.auth.take();
    if access.is_anonymous() {
        *registry = None;
    }
    auth
}

impl crate::Asset {
    pub fn validate(&self) -> anyhow::Result<()> {
        if let Some(connection) = self.connection() {
            connection.validate()?;
        }
        if let Self::Kernel { name } = self {
            crate::ensure_kernel_name(name)?;
        }
        if let Self::Remote { url, sha256, .. } = self {
            firemage_errors::ensure_valid!(
                sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit()),
                "remote asset requires a 64-character hexadecimal SHA-256 digest"
            );
            let parsed =
                url::Url::parse(url).map_err(|_| firemage_errors::invalid!("invalid asset URL"))?;
            firemage_errors::ensure_valid!(
                url.len() <= 4096
                    && parsed.scheme() == "https"
                    && parsed.host_str().is_some()
                    && parsed.username().is_empty()
                    && parsed.password().is_none(),
                "asset URL must be HTTPS without credentials"
            );
        }
        if let Self::Oci {
            image,
            size_mib,
            registry,
            ..
        } = self
        {
            firemage_errors::ensure_valid!(
                (16..=MAX_OCI_DISK_MIB).contains(size_mib),
                "OCI disk size must be 16-65536 MiB"
            );
            let (name, digest) = image
                .split_once('@')
                .map_or((image.as_str(), None), |(name, digest)| {
                    (name, Some(digest))
                });
            firemage_errors::ensure_valid!(
                !name.is_empty()
                    && image.len() <= 2048
                    && !name.starts_with('-')
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-/:".contains(&b))
                    && !name.contains("://"),
                "invalid OCI image reference"
            );
            if let Some(digest) = digest {
                firemage_errors::ensure_valid!(
                    digest
                        .strip_prefix("sha256:")
                        .is_some_and(|hex| hex.len() == 64
                            && hex
                                .bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))),
                    "OCI digest must be sha256 followed by 64 lowercase hexadecimal characters"
                );
            }
            let last = name.rsplit('/').next().unwrap_or_default();
            firemage_errors::ensure_valid!(!last.is_empty(), "OCI repository name is missing");
            if let Some((repository, tag)) = last.split_once(':') {
                firemage_errors::ensure_valid!(
                    !repository.is_empty()
                        && !tag.is_empty()
                        && tag.len() <= 128
                        && (tag.as_bytes()[0].is_ascii_alphanumeric() || tag.starts_with('_'))
                        && tag
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
                    "invalid OCI image tag"
                );
            }
            if let Some(registry) = registry {
                registry.validate()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

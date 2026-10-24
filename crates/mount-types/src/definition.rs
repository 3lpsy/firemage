use crate::{Limits, MountStartup};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConflictPolicy {
    #[default]
    HostWins,
    VmWins,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Direction {
    #[default]
    Bidirectional,
    HostToVm,
    VmToHost,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum S3Backend {
    Aws,
    Garage,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum MountSource {
    Local {
        path: String,
    },
    Remote {
        endpoint_id: String,
    },
    S3 {
        backend: S3Backend,
        endpoint: String,
        region: String,
        bucket: String,
        prefix: String,
        credential_provider: String,
        #[serde(default)]
        upstream_proxy: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connection: Option<firemage_outbound_types::OutboundConnection>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Permissions {
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub file_mode: u32,
    pub directory_mode: u32,
    pub xattrs: Vec<String>,
}

impl Default for Permissions {
    fn default() -> Self {
        Self {
            uid: None,
            gid: None,
            file_mode: 0o644,
            directory_mode: 0o755,
            xattrs: Vec::new(),
        }
    }
}

impl Permissions {
    pub fn ensure_valid(&self) -> Result<(), String> {
        if self.uid == Some(u32::MAX) || self.gid == Some(u32::MAX) {
            return Err("mount owner IDs must not use the unchanged-owner sentinel".into());
        }
        if self.xattrs.len() > 32
            || self
                .xattrs
                .iter()
                .any(|name| !name.starts_with("user.") || name.len() > 255 || name.contains('\0'))
        {
            return Err("only explicitly named user xattrs are supported".into());
        }
        if self.file_mode & !0o777 != 0 || self.directory_mode & !0o777 != 0 {
            return Err("mount permissions must not contain privileged bits".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountDefinition {
    pub name: String,
    pub source: MountSource,
    #[serde(default = "default_ignore_patterns")]
    pub ignore: Vec<String>,
    #[serde(
        default = "crate::default_include_patterns",
        skip_serializing_if = "crate::is_default_include_patterns"
    )]
    pub include: Vec<String>,
    #[serde(default)]
    pub conflict_policy: ConflictPolicy,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub permissions: Permissions,
}

/// Common build trees and credential files. Applied when a definition is created;
/// stored definitions keep the list they were created with.
pub fn default_ignore_patterns() -> Vec<String> {
    [
        ".git",
        "target",
        "node_modules",
        ".env",
        ".env.*",
        ".envrc",
        ".npmrc",
        ".netrc",
        ".ssh",
        ".aws",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

impl MountDefinition {
    pub fn ensure_valid(&self) -> Result<(), String> {
        if self.name.is_empty()
            || self.name.len() > 64
            || !self
                .name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        {
            return Err("invalid mount name".into());
        }
        self.filter().ensure_valid()?;
        self.permissions.ensure_valid()?;
        self.limits.ensure_valid()?;
        match &self.source {
            MountSource::Local { path } if !is_absolute_path(path) => {
                Err("mount source must be an absolute path".into())
            }
            MountSource::Remote { endpoint_id }
                if endpoint_id.is_empty() || endpoint_id.len() > 128 =>
            {
                Err("invalid remote endpoint identity".into())
            }
            MountSource::S3 {
                endpoint,
                region,
                bucket,
                prefix,
                credential_provider,
                connection,
                upstream_proxy,
                ..
            } => {
                if endpoint.is_empty()
                    || endpoint.len() > 2048
                    || region.is_empty()
                    || region.len() > 64
                    || bucket.is_empty()
                    || bucket.len() > 255
                    || bucket.contains('/')
                    || prefix.len() > 1024
                    || prefix.starts_with('/')
                    || prefix.contains('\0')
                    || prefix.split('/').any(|p| p == "." || p == "..")
                    || credential_provider.is_empty()
                    || credential_provider.len() > 128
                {
                    return Err("invalid object storage mount source".into());
                }
                if let Some(connection) = connection {
                    connection.validate().map_err(|error| error.to_string())?;
                    if upstream_proxy.is_some() {
                        return Err("choose connection or legacy upstream_proxy".into());
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachmentDefinition {
    pub mount_id: String,
    pub guest_path: String,
    #[serde(default)]
    pub direction: Direction,
    #[serde(default, skip_serializing_if = "is_false")]
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "MountStartup::is_background")]
    pub startup: MountStartup,
    #[serde(default)]
    pub permissions: Permissions,
}

impl AttachmentDefinition {
    pub fn is_guest_read_only(&self) -> bool {
        self.read_only && self.direction == Direction::HostToVm
    }

    /// Startup is a next-boot preference, outside the data-binding identity.
    pub fn is_data_binding_equal(&self, other: &Self) -> bool {
        self.mount_id == other.mount_id
            && self.guest_path == other.guest_path
            && self.direction == other.direction
            && self.read_only == other.read_only
            && self.permissions == other.permissions
    }

    /// Preserve the existing content fingerprint regardless of a startup preference.
    pub fn data_binding(&self) -> Self {
        Self {
            startup: MountStartup::Background,
            ..self.clone()
        }
    }

    pub fn ensure_valid(&self) -> Result<(), String> {
        if self.read_only && self.direction == Direction::Bidirectional {
            return Err("read-only mounts require a one-way direction".into());
        }
        if self.mount_id.is_empty()
            || self.mount_id.len() > 128
            || !is_absolute_path(&self.guest_path)
            || self.guest_path == "/"
        {
            return Err("invalid mount attachment".into());
        }
        self.permissions.ensure_valid()
    }
}

fn is_false(value: &bool) -> bool {
    !value
}

pub fn is_absolute_path(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 4096
        && !path.contains('\0')
        && !path.split('/').any(|part| part == "." || part == "..")
}

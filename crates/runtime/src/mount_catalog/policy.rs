#![allow(unsafe_code)]
use crate::Runtime;
use firemage_wire::{MountDefinition, MountSource};
use std::{os::unix::fs::MetadataExt, path::Path};

impl Runtime {
    pub async fn validate_mount_source(
        &self,
        owner: &str,
        definition: &mut MountDefinition,
    ) -> anyhow::Result<String> {
        definition
            .ensure_valid()
            .map_err(|error| firemage_errors::invalid!("{error}"))?;
        if let MountSource::S3 {
            connection,
            upstream_proxy,
            ..
        } = &definition.source
        {
            firemage_errors::ensure_valid!(
                connection.is_some() && upstream_proxy.is_none(),
                "S3 source connection must explicitly select Direct or an owned proxy; upstream_proxy requires migration"
            );
        }
        let policy = self.config.mount_policy();
        let limits = &definition.limits;
        firemage_errors::ensure_valid!(
            limits.max_bytes_per_second <= policy.limits.max_bytes_per_second
                && limits.max_entries <= policy.limits.max_entries
                && limits.max_file_bytes <= policy.limits.max_file_bytes
                && limits.max_total_bytes <= policy.limits.max_total_bytes
                && limits.max_streams <= policy.limits.max_streams
                && limits.max_frame_bytes <= policy.limits.max_frame_bytes
                && limits.max_baseline_revisions <= policy.limits.max_baseline_revisions,
            "mount limits exceed host policy"
        );
        if !matches!(definition.source, MountSource::Local { .. }) {
            let uid = policy
                .worker_uid
                .or_else(|| {
                    let value = unsafe { libc::geteuid() };
                    (value > 0).then_some(value)
                })
                .ok_or_else(|| anyhow::anyhow!("configure a non-root mount worker uid"))?;
            let gid = policy
                .worker_gid
                .or_else(|| {
                    let value = unsafe { libc::getegid() };
                    (value > 0).then_some(value)
                })
                .ok_or_else(|| anyhow::anyhow!("configure a non-root mount worker gid"))?;
            firemage_errors::ensure_valid!(
                definition.permissions.uid.is_none_or(|v| v == uid)
                    && definition.permissions.gid.is_none_or(|v| v == gid),
                "mount identity exceeds host grant"
            );
            definition.permissions.uid = Some(uid);
            definition.permissions.gid = Some(gid);
        }
        match &mut definition.source {
            MountSource::Local { path } => {
                let resolved = std::fs::canonicalize(&*path)?;
                let grant = policy
                    .roots
                    .iter()
                    .find(|grant| {
                        std::fs::canonicalize(&grant.path)
                            .is_ok_and(|root| resolved.starts_with(root))
                    })
                    .ok_or_else(|| {
                        firemage_errors::invalid!("mount source is outside allowed host roots")
                    })?;
                let data = std::fs::canonicalize(self.config.data_dir())?;
                firemage_errors::ensure_valid!(
                    !is_directory_overlap(&resolved, &data)?,
                    "mount must not expose the host data directory"
                );
                for reserved in ["/proc", "/sys", "/dev", "/run", "/etc", "/root", "/boot"] {
                    firemage_errors::ensure_valid!(
                        !is_directory_overlap(&resolved, Path::new(reserved))?,
                        "mount source overlaps protected host files"
                    );
                }
                let metadata = std::fs::metadata(&resolved)?;
                firemage_errors::ensure_valid!(
                    metadata.is_dir(),
                    "mount source must be a directory"
                );
                firemage_errors::ensure_valid!(
                    definition
                        .permissions
                        .uid
                        .is_none_or(|uid| uid == grant.uid)
                        && definition
                            .permissions
                            .gid
                            .is_none_or(|gid| gid == grant.gid),
                    "mount ownership exceeds host grant"
                );
                definition.permissions.uid = Some(grant.uid);
                definition.permissions.gid = Some(grant.gid);
                *path = resolved
                    .to_str()
                    .ok_or_else(|| anyhow::anyhow!("mount root is not UTF-8"))?
                    .into();
                Ok(format!("local:{}:{}", metadata.dev(), metadata.ino()))
            }
            MountSource::Remote { endpoint_id } => {
                firemage_errors::ensure_valid!(
                    policy.allow_remote,
                    "remote directory mounts are disabled by host policy"
                );
                Ok(format!("remote:{owner}:{endpoint_id}"))
            }
            MountSource::S3 {
                endpoint,
                bucket,
                prefix,
                credential_provider,
                upstream_proxy,
                connection,
                ..
            } => {
                let origin = url::Url::parse(endpoint)?;
                let grant = policy
                    .object_storage
                    .iter()
                    .find(|grant| {
                        url::Url::parse(&grant.endpoint).is_ok_and(|value| value == origin)
                            && grant.bucket == *bucket
                            && is_prefix(prefix, &grant.prefix)
                    })
                    .ok_or_else(|| {
                        firemage_errors::invalid!("object storage source is outside host grants")
                    })?;
                firemage_errors::ensure_valid!(
                    origin.username().is_empty()
                        && origin.password().is_none()
                        && origin.path() == "/"
                        && origin.query().is_none()
                        && origin.fragment().is_none(),
                    "invalid object storage origin"
                );
                firemage_errors::ensure_valid!(
                    !grant.require_proxy
                        || connection.as_ref().is_some_and(|connection| matches!(
                            connection.route,
                            firemage_wire::OutboundRoute::Proxy { .. }
                        ),),
                    "object storage source requires an upstream proxy"
                );
                if let Some(connection) = connection {
                    self.resource_client(owner, connection, None, &[])
                        .await?
                        .ensure_authorized()
                        .await?;
                }
                if let Some(id) = upstream_proxy {
                    firemage_queries::upstream_proxy(&self.db, owner, id).await?;
                }
                let provider =
                    firemage_queries::credential_provider(&self.db, owner, credential_provider)
                        .await?;
                let source: firemage_wire::ProviderSource = serde_json::from_str(&provider.spec)?;
                firemage_errors::ensure_valid!(
                    source.is_aws_provider(),
                    "object storage requires an AWS credential provider"
                );
                self.validate_provider_source(owner, &source).await?;
                *endpoint = origin.to_string();
                *prefix = prefix.trim_end_matches('/').to_owned();
                Ok(format!("s3:{endpoint}:{bucket}:{prefix}"))
            }
        }
    }
    pub(super) fn ensure_mount_source_unique(
        &self,
        definition: &MountDefinition,
        identity: &str,
        current: Option<&str>,
        mounts: &[firemage_orm::mounts::Model],
    ) -> anyhow::Result<()> {
        for row in mounts.iter().filter(|row| Some(row.id.as_str()) != current) {
            firemage_errors::ensure_state!(
                row.source_identity != identity,
                "source already belongs to a mount; share that mount"
            );
            let other: MountDefinition = serde_json::from_str(&row.spec)?;
            let overlap = match (&definition.source, &other.source) {
                (MountSource::Local { path: a }, MountSource::Local { path: b }) => {
                    is_directory_overlap(Path::new(a), Path::new(b))?
                }
                (
                    MountSource::S3 {
                        endpoint: a,
                        bucket: ab,
                        prefix: ap,
                        ..
                    },
                    MountSource::S3 {
                        endpoint: b,
                        bucket: bb,
                        prefix: bp,
                        ..
                    },
                ) => a == b && ab == bb && (is_prefix(ap, bp) || is_prefix(bp, ap)),
                _ => false,
            };
            firemage_errors::ensure_state!(
                !overlap,
                "source overlaps an existing mount; share that mount"
            );
        }
        Ok(())
    }
}
fn is_prefix(value: &str, prefix: &str) -> bool {
    let prefix = prefix.trim_end_matches('/');
    prefix.is_empty()
        || value == prefix
        || value
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

// Compare ancestor identities as well as paths so bind aliases cannot create two coordinators.
fn is_directory_overlap(a: &Path, b: &Path) -> anyhow::Result<bool> {
    if a.starts_with(b) || b.starts_with(a) {
        return Ok(true);
    }
    let identity = |path: &Path| -> std::io::Result<(u64, u64)> {
        let metadata = std::fs::metadata(path)?;
        Ok((metadata.dev(), metadata.ino()))
    };
    let a_id = identity(a)?;
    let b_id = match identity(b) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    for parent in a.ancestors() {
        if identity(parent)? == b_id {
            return Ok(true);
        }
    }
    for parent in b.ancestors() {
        if identity(parent)? == a_id {
            return Ok(true);
        }
    }
    Ok(false)
}

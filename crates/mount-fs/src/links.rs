use crate::{FilesystemEndpoint, sys};
use firemage_mount_sync::{changed, endpoint_context};
use firemage_mount_types::RelativePath;
use std::{io, os::fd::AsRawFd};

#[derive(Debug)]
struct UnsafeLink(String);
impl std::fmt::Display for UnsafeLink {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}
impl std::error::Error for UnsafeLink {}

pub(crate) fn is_unsafe_link(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|cause| cause.is::<UnsafeLink>())
}

fn message(target: &[u8], cause: impl std::fmt::Display) -> String {
    let bounded = |bytes: &[u8], limit| {
        let mut escaped = bytes.escape_ascii();
        let mut value: String = escaped.by_ref().take(limit).map(char::from).collect();
        if escaped.next().is_some() {
            value.push_str("...");
        }
        value
    };
    let cause = cause.to_string();
    let cause = cause.strip_prefix("symlink ").unwrap_or(&cause);
    format!(
        "Cannot sync symlink: {} (target: {}).",
        bounded(cause.as_bytes(), 80),
        bounded(target, 64)
    )
}

struct Observation {
    path: RelativePath,
    version: libc::stat,
}

impl FilesystemEndpoint {
    pub(crate) fn normalize_link(
        &self,
        path: &RelativePath,
        target: &[u8],
    ) -> Result<Vec<u8>, String> {
        firemage_mount_types::normalize_link_target(path, target, self.link_root.as_ref())
            .map_err(|cause| message(target, cause))
    }

    pub(crate) fn ensure_link_chain(&self, path: &RelativePath, target: &[u8]) -> io::Result<()> {
        self.ensure_link_chain_with(path, target, &mut |_| {})
    }

    fn ensure_link_chain_with(
        &self,
        path: &RelativePath,
        target: &[u8],
        observed: &mut dyn FnMut(&RelativePath),
    ) -> io::Result<()> {
        let mut observations = Vec::new();
        let mut failure = None;
        let result = firemage_mount_types::ensure_link_chain(path, target, |component| {
            let result = (|| {
                if let Some(operation) = &self.operation {
                    operation.checkpoint()?;
                }
                if component == path {
                    return Ok(Some(target.to_vec()));
                }
                self.read_chain_link(component, &mut observations)
            })();
            match result {
                Ok(link) => {
                    observed(component);
                    Ok(link)
                }
                Err(error) => {
                    failure = Some(error);
                    Err("chain inspection failed".into())
                }
            }
        });
        if let Some(error) = failure {
            return Err(error);
        }
        result.map_err(|cause| io::Error::other(UnsafeLink(message(target, cause))))?;
        for observation in observations {
            if let Some(operation) = &self.operation {
                operation.checkpoint()?;
            }
            let current = sys::parent(&self.root, observation.path.as_bytes())
                .and_then(|(parent, name)| sys::stat_at(parent.as_raw_fd(), &name))
                .map_err(|error| match error.raw_os_error() {
                    Some(libc::ELOOP | libc::EXDEV) => {
                        changed(message(target, "chain ancestor changed during inspection"))
                    }
                    _ => crate::races::observed(error),
                })?;
            if !sys::same(&observation.version, &current) {
                return Err(changed(message(target, "chain changed during inspection")));
            }
        }
        Ok(())
    }

    fn read_chain_link(
        &self,
        path: &RelativePath,
        observations: &mut Vec<Observation>,
    ) -> io::Result<Option<Vec<u8>>> {
        let (parent, name) = match sys::parent(&self.root, path.as_bytes()) {
            Ok(value) => value,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(endpoint_context(error, path)),
        };
        let before = match sys::stat_at(parent.as_raw_fd(), &name) {
            Ok(stat) => stat,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(endpoint_context(error, path)),
        };
        if before.st_mode & libc::S_IFMT != libc::S_IFLNK {
            return Ok(None);
        }
        let raw = sys::read_link(parent.as_raw_fd(), &name).map_err(crate::races::observed)?;
        if !sys::same(
            &before,
            &sys::stat_at(parent.as_raw_fd(), &name).map_err(crate::races::observed)?,
        ) {
            return Err(changed(message(&raw, "changed while reading its target")));
        }
        let target = self
            .normalize_link(path, &raw)
            .map_err(|cause| io::Error::other(UnsafeLink(cause)))?;
        if observations.len() == 128 {
            return Err(io::Error::other(UnsafeLink(message(
                &raw,
                "chain has more than 128 links",
            ))));
        }
        observations.push(Observation {
            path: path.clone(),
            version: before,
        });
        Ok(Some(target))
    }
}

#[cfg(test)]
#[path = "tests/link_proof_tests.rs"]
mod tests;

use crate::{
    Check,
    preflight::{DataDir, directory_trust},
};
use firemage_config::{MountRootGrant, Server};
use std::{os::unix::fs::MetadataExt, path::Path};

/// kernel-dir, asset-dir, snapshot-dir, oci-cache and mount-roots rows.
pub(crate) fn checks(config: &Server) -> Vec<Check> {
    vec![
        directory("kernel-dir", &config.kernel_dir()),
        directory("asset-dir", &config.asset_dir()),
        directory("snapshot-dir", &config.snapshot_dir()),
        oci_cache(
            &config.data_dir().join("oci-cache"),
            config.oci_cache_max_bytes(),
        ),
        mount_roots(&config.mount_policy().roots, |path| {
            std::fs::metadata(path).map(|meta| (meta.uid(), meta.gid()))
        }),
    ]
}

/// Shared OCI layer cache size against its cap. Reads only, so it never creates the cache;
/// the data-dir row covers its parents.
pub(crate) fn oci_cache(path: &Path, cap: u64) -> Check {
    let used = match firemage_oci::footprint(path) {
        Ok(Some(used)) => used,
        Ok(None) => return Check::skip("oci-cache", "no OCI pull has used the cache yet"),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            return Check::skip("oci-cache", "needs root to read the data directory");
        }
        Err(error) => return Check::warn("oci-cache", format!("{}: {error}", path.display())),
    };
    let message = format!(
        "{} of {} in {} blobs",
        size(used.bytes),
        size(cap),
        used.blobs
    );
    if used.bytes > cap {
        Check::warn("oci-cache", format!("{message}, above the cap"))
            .with_fix("run `firemage host image-cache prune`")
    } else {
        Check::ok("oci-cache", message)
    }
}

fn size(bytes: u64) -> String {
    const GIB: u64 = 1024 * 1024 * 1024;
    if bytes >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB as f64)
    } else {
        format!("{} MiB", bytes.div_ceil(1024 * 1024))
    }
}

/// Catalog directories Firemage creates on first use: missing under a protected parent is
/// fine (a fresh `direct init` has none), an untrusted directory or parent is risky.
pub(crate) fn directory(id: &'static str, path: &Path) -> Check {
    let path_text = path.display();
    match directory_trust(path) {
        DataDir::Trusted => Check::ok(id, format!("{path_text} is root-owned and protected")),
        DataDir::Missing(Ok(())) => Check::ok(
            id,
            format!("{path_text} does not exist yet; Firemage creates it under a protected parent"),
        ),
        DataDir::Untrusted(error) | DataDir::Missing(Err(error)) => Check::warn(id, error)
            .with_fix("make it and every parent root-owned and not group/world writable"),
    }
}

/// Mount roots exist and carry the owner their grant names.
pub(crate) fn mount_roots(
    roots: &[MountRootGrant],
    owner: impl Fn(&Path) -> std::io::Result<(u32, u32)>,
) -> Check {
    if roots.is_empty() {
        return Check::skip("mount-roots", "no mount roots granted");
    }
    let problems: Vec<_> = roots
        .iter()
        .filter_map(|root| {
            let path = root.path.display();
            match owner(&root.path) {
                Ok(owner) if owner == (root.uid, root.gid) => None,
                Ok((uid, gid)) => Some(format!(
                    "{path} is owned by {uid}:{gid}, its grant names {}:{}",
                    root.uid, root.gid
                )),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    Some(format!("{path} is missing"))
                }
                Err(error) => Some(format!("{path}: {error}")),
            }
        })
        .collect();
    if problems.is_empty() {
        Check::ok(
            "mount-roots",
            format!("{} root(s) match their grants", roots.len()),
        )
    } else {
        Check::warn("mount-roots", problems.join("; "))
            .with_fix("create each root and chown it to the uid:gid of its grant")
    }
}

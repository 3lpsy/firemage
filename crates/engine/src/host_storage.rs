use firemage_config::Server;
use firemage_wire::{DirectoryUsage, HostStorage};
use std::{
    collections::HashSet,
    os::unix::fs::MetadataExt,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;

type Roots = Vec<(String, PathBuf)>;
struct Cached {
    roots: Roots,
    at: Instant,
    value: HostStorage,
}
type Cache = Arc<Mutex<Option<Cached>>>;
static CACHE: OnceLock<Cache> = OnceLock::new();

/// Serialize and cache scans so refreshing the page never queues concurrent directory walks.
pub(crate) async fn usage(config: &Server) -> anyhow::Result<HostStorage> {
    cached_usage(
        CACHE.get_or_init(|| Arc::new(Mutex::new(None))).clone(),
        roots(config),
        measure,
    )
    .await
}

async fn cached_usage(
    cache: Cache,
    roots: Roots,
    scan: impl FnOnce(Roots) -> HostStorage + Send + 'static,
) -> anyhow::Result<HostStorage> {
    let mut cached = cache.lock_owned().await;
    if let Some(entry) = cached
        .as_ref()
        .filter(|entry| entry.roots == roots && entry.at.elapsed() < Duration::from_secs(60))
    {
        return Ok(entry.value.clone());
    }
    // Keep the scan serialized even if its requesting HTTP future is cancelled.
    Ok(tokio::task::spawn_blocking(move || {
        let value = scan(roots.clone());
        *cached = Some(Cached {
            roots,
            at: Instant::now(),
            value: value.clone(),
        });
        value
    })
    .await?)
}

fn roots(config: &Server) -> Roots {
    let data = config.data_dir();
    let mut roots: Roots = vec![
        ("Assets".into(), config.asset_dir()),
        ("Kernels".into(), config.kernel_dir()),
        ("Snapshots".into(), config.snapshot_dir()),
        ("VMs and runs".into(), data.join("vms")),
        ("OCI cache".into(), data.join("oci-cache")),
        ("Mount state".into(), data.join("mount-state")),
    ];
    if let Some(path) = &config.webui_dir {
        roots.push(("Web UI".into(), path.clone()));
    }
    roots.push(("Other runtime data".into(), data));
    for (_, path) in &mut roots {
        *path = std::fs::canonicalize(&*path)
            .unwrap_or_else(|_| std::path::absolute(&*path).unwrap_or_else(|_| path.clone()));
    }
    let mut unique: Roots = Vec::new();
    for (name, path) in roots {
        if let Some((existing, _)) = unique.iter_mut().find(|(_, candidate)| candidate == &path) {
            existing.push_str(" / ");
            existing.push_str(&name);
        } else {
            unique.push((name, path));
        }
    }
    unique
}

fn measure(roots: Roots) -> HostStorage {
    measure_limited(roots, 1_000_000, Instant::now() + Duration::from_secs(5))
}

fn measure_limited(roots: Roots, limit: usize, deadline: Instant) -> HostStorage {
    let mut seen = HashSet::new();
    let mut visited = 0usize;
    let directories = roots
        .iter()
        .map(|(name, root)| {
            let mut result = DirectoryUsage {
                name: name.clone(),
                path: root.display().to_string(),
                allocated_bytes: 0,
                complete: true,
            };
            let mut pending = vec![root.clone()];
            while let Some(path) = pending.pop() {
                if visited >= limit || Instant::now() >= deadline {
                    result.complete = false;
                    break;
                }
                visited += 1;
                if path != *root && roots.iter().any(|(_, other)| other == &path) {
                    continue;
                }
                let meta = match std::fs::symlink_metadata(&path) {
                    Ok(meta) => meta,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(_) => {
                        result.complete = false;
                        continue;
                    }
                };
                if !seen.insert((meta.dev(), meta.ino())) {
                    continue;
                }
                result.allocated_bytes = result
                    .allocated_bytes
                    .saturating_add(meta.blocks().saturating_mul(512));
                // Symlinks are counted, never followed. Sparse files use allocated blocks.
                if meta.is_dir() {
                    match std::fs::read_dir(&path) {
                        Ok(entries) => {
                            for entry in entries {
                                if visited >= limit || Instant::now() >= deadline {
                                    result.complete = false;
                                    break;
                                }
                                visited += 1;
                                match entry {
                                    Ok(entry) => pending.push(entry.path()),
                                    Err(_) => result.complete = false,
                                }
                            }
                        }
                        Err(_) => result.complete = false,
                    }
                }
            }
            result
        })
        .collect();
    HostStorage {
        measured_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        directories,
    }
}

#[cfg(test)]
#[path = "tests/host_storage_tests.rs"]
mod tests;

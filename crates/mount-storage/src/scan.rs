use crate::{S3Storage, cache::POLL_INTERVAL};
use firemage_mount_types::{Entry, EntryKind, Manifest, RelativePath};
use std::{collections::BTreeSet, time::Instant};

impl S3Storage {
    pub async fn scan(&self) -> anyhow::Result<Manifest> {
        self.scan_inner(false).await
    }
    pub async fn poll_scan(&self) -> anyhow::Result<Manifest> {
        self.scan_inner(true).await
    }
    async fn scan_inner(&self, allow_cached: bool) -> anyhow::Result<Manifest> {
        self.ensure_authorized().await?;
        let _guard = self.scan_lock.lock().await;
        self.ensure_authorized().await?;
        {
            let cache = self
                .cache
                .lock()
                .map_err(|_| anyhow::anyhow!("object cache lock failed"))?;
            if let Some((checked, manifest)) = &cache.manifest
                && allow_cached
                && checked.elapsed() < POLL_INTERVAL
            {
                return Ok(manifest.clone());
            }
        }
        if self
            .metadata_writes
            .load(std::sync::atomic::Ordering::Relaxed)
            >= self.grant.limits.max_entries.min(128)
        {
            self.collect_metadata_locked().await?;
        }
        let started = Instant::now();
        let mut manifest = Manifest::new();
        let (objects, mut retained) = self.list().await?;
        let keys: BTreeSet<_> = objects.iter().map(|object| object.key.clone()).collect();
        for object in objects {
            let name = object
                .key
                .strip_prefix(&self.grant.root_prefix())
                .ok_or_else(|| anyhow::anyhow!("object outside mount"))?;
            if name.is_empty() {
                continue;
            }
            let path = RelativePath::new(name.trim_end_matches('/').as_bytes())
                .map_err(anyhow::Error::msg)?;
            self.grant.key(&path)?;
            let (entry, etag) = self
                .observe_object(&object.key, &path)
                .await?
                .ok_or_else(|| anyhow::anyhow!("object disappeared during scan"))?;
            anyhow::ensure!(etag == object.etag, "object changed during scan");
            let observed_size = match &entry.kind {
                EntryKind::File { size, .. } => *size,
                EntryKind::Symlink { target } => target.len() as u64,
                EntryKind::Directory => 0,
            };
            anyhow::ensure!(
                observed_size == object.size,
                "object size changed during scan"
            );
            anyhow::ensure!(
                manifest.insert(path.clone(), entry).is_none(),
                "conflicting object file and directory keys"
            );
            let mut parent = path.as_bytes();
            while let Some(index) = parent.iter().rposition(|b| *b == b'/') {
                parent = &parent[..index];
                let path = RelativePath::new(parent).map_err(anyhow::Error::msg)?;
                let entry = manifest.entry(path).or_insert(Entry {
                    kind: EntryKind::Directory,
                    mode: 0o755,
                    hardlink: None,
                    xattrs: Default::default(),
                    modified_ns: None,
                });
                anyhow::ensure!(
                    matches!(entry.kind, EntryKind::Directory),
                    "object parent is not a directory"
                );
            }
            anyhow::ensure!(
                manifest.len() <= self.grant.limits.max_entries,
                "object mount entry quota exceeded"
            );
        }
        for path in &retained {
            if !self.filters.is_selected(path) && self.filters.is_traversable(path) {
                manifest
                    .entry(path.clone())
                    .or_insert_with(crate::observe::implicit_directory);
            }
        }
        let invalid_links = manifest
            .iter()
            .filter_map(|(path, entry)| {
                entry.hardlink.as_ref().and_then(|leader| {
                    let valid = manifest.get(leader).is_some_and(|other| {
                        other.hardlink.is_none()
                            && other.kind == entry.kind
                            && other.mode == entry.mode
                            && other.xattrs == entry.xattrs
                    });
                    (!valid).then(|| path.clone())
                })
            })
            .collect::<Vec<_>>();
        for path in invalid_links {
            if let Some(entry) = manifest.get_mut(&path) {
                entry.hardlink = None;
            }
        }
        self.filters.filter_manifest(&mut manifest, &mut retained)?;
        anyhow::ensure!(
            manifest.len() <= self.grant.limits.max_entries,
            "object mount entry quota exceeded"
        );
        self.ensure_authorized().await?;
        let mut cache = self
            .cache
            .lock()
            .map_err(|_| anyhow::anyhow!("object cache lock failed"))?;
        cache.content.retain(|key, _| keys.contains(key));
        cache.retained = retained;
        cache.manifest = Some((started, manifest.clone()));
        Ok(manifest)
    }
}

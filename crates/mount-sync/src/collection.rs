use crate::Coordinator;
use firemage_mount_types::{Digest, EntryKind};
use std::collections::BTreeSet;
use std::io;

impl Coordinator {
    pub(crate) fn pinned_digests(&self) -> BTreeSet<Digest> {
        let mut pinned: BTreeSet<_> = self.progress.pins().copied().collect();
        pinned.extend(
            self.journal
                .staging
                .values()
                .flat_map(|pins| pins.digests.iter().copied()),
        );
        if let Some(pending) = &self.journal.pending {
            pinned.extend(&pending.pinned);
            pinned.extend(
                pending
                    .desired
                    .values()
                    .filter_map(|entry| match entry.kind {
                        EntryKind::File { digest, .. } => Some(digest),
                        _ => None,
                    }),
            );
        }
        self.active_content_pins(&mut pinned);
        pinned
    }

    pub(crate) fn measure_object_bytes(root: &std::path::Path) -> io::Result<u64> {
        std::fs::read_dir(root.join("objects"))?.try_fold(0u64, |total, row| {
            total
                .checked_add(row?.metadata()?.len())
                .ok_or_else(|| io::Error::other("mount staging size overflow"))
        })
    }

    pub(crate) fn with_content_pins<T>(
        &self,
        work: impl FnOnce(&dyn Fn(&Digest) -> bool) -> io::Result<T>,
    ) -> io::Result<T> {
        if let Some(pins) = &self.pipeline_pins {
            work(&|digest| pins.is_pinned(digest))
        } else {
            let pins = self.pinned_digests();
            work(&|digest| pins.contains(digest))
        }
    }

    pub(crate) fn resume_content_maintenance(&self) -> io::Result<()> {
        if !self.packs.borrow().is_maintenance_pending() {
            return Ok(());
        }
        let result = self.with_content_pins(|is_pinned| {
            self.packs
                .borrow_mut()
                .resume_maintenance(is_pinned, self.operation.as_ref())
        });
        self.verified.borrow_mut().clear();
        let measured = Self::measure_object_bytes(&self.root);
        if let Ok(bytes) = measured.as_ref() {
            self.object_bytes.set(*bytes);
        }
        result?;
        measured?;
        Ok(())
    }

    pub(crate) fn collect_objects(&mut self) -> io::Result<()> {
        let mut expired = false;
        for id in self
            .baselines
            .stale(self.revision(), self.limits.max_baseline_revisions)
        {
            if self.progress.owners.contains_key(&id) {
                continue;
            }
            self.baselines.remove(&id)?;
            self.journal.expired.insert(id);
            expired = true;
        }
        if self.journal.expired.len() > 1024 {
            return Err(io::Error::other("mount attachment baseline quota exceeded"));
        }
        if expired {
            self.persist()?;
        }
        self.resume_content_maintenance()?;
        let mut candidates: BTreeSet<_> = self.packs.borrow().digests().copied().collect();
        for entry in std::fs::read_dir(self.root.join("objects"))? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.len() == 64
                && name
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                let mut digest = [0; 32];
                hex::decode_to_slice(name, &mut digest).map_err(io::Error::other)?;
                candidates.insert(digest);
            }
        }
        self.with_content_pins(|is_pinned| {
            if candidates.iter().any(|digest| !is_pinned(digest)) {
                // Publish the surviving references before removing old recovery content.
                self.persist()?;
                self.collect_content_candidates(&candidates, is_pinned)?;
            }
            Ok(())
        })
    }

    /// The caller must durably retire references before selective collection.
    pub(crate) fn collect_content_candidates(
        &self,
        candidates: &BTreeSet<Digest>,
        is_pinned: &dyn Fn(&Digest) -> bool,
    ) -> io::Result<()> {
        self.flush_content()?;
        let result = (|| {
            let (removed, digests) = self
                .packs
                .borrow_mut()
                .collect_candidates(candidates, is_pinned)?;
            self.object_bytes.set(
                self.object_bytes
                    .get()
                    .checked_sub(removed)
                    .ok_or_else(|| io::Error::other("mount staging accounting is inconsistent"))?,
            );
            for digest in digests {
                self.verified.borrow_mut().remove(&digest);
            }
            for digest in candidates {
                if is_pinned(digest) {
                    continue;
                }
                let path = self.root.join("objects").join(hex::encode(digest));
                let metadata = match std::fs::symlink_metadata(&path) {
                    Ok(metadata) => metadata,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error),
                };
                if !metadata.is_file() {
                    return Err(io::Error::other("invalid mount recovery object"));
                }
                std::fs::remove_file(path)?;
                self.objects_dirty.set(true);
                self.object_bytes.set(
                    self.object_bytes
                        .get()
                        .checked_sub(metadata.len())
                        .ok_or_else(|| {
                            io::Error::other("mount staging accounting is inconsistent")
                        })?,
                );
                self.verified.borrow_mut().remove(digest);
            }
            if self.objects_dirty.get() || self.packs.borrow().is_dirty() {
                std::fs::File::open(self.root.join("objects"))?.sync_all()?;
                self.objects_dirty.set(false);
                self.packs.borrow_mut().clear_dirty();
            }
            if let Some(context) = &self.operation {
                context.set_recovery_store_bytes(self.object_bytes.get());
            }
            Ok(())
        })();
        if result.is_err() {
            self.verified.borrow_mut().clear();
            self.object_bytes
                .set(Self::measure_object_bytes(&self.root)?);
        }
        result
    }
}

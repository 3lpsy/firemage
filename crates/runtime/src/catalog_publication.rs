use crate::Runtime;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
};

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(crate) enum Catalog {
    Assets,
    Snapshots,
}
impl Catalog {
    fn lock(self) -> &'static str {
        match self {
            Self::Assets => "file-assets",
            Self::Snapshots => "snapshot-library",
        }
    }
    fn directory(self, runtime: &Runtime) -> PathBuf {
        match self {
            Self::Assets => runtime.config.asset_dir(),
            Self::Snapshots => runtime.config.snapshot_dir(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    catalog: Catalog,
    directory: PathBuf,
    names: Vec<String>,
}

/// A private intent records only filenames owned by this publication, never a directory sweep.
pub(crate) struct Publication {
    path: PathBuf,
    record: Record,
}
impl Publication {
    pub(crate) fn begin(
        runtime: &Runtime,
        catalog: Catalog,
        names: Vec<String>,
    ) -> anyhow::Result<Self> {
        let directory = std::fs::canonicalize(catalog.directory(runtime))?;
        let journal = runtime.config.data_dir().join("catalog-publications");
        std::fs::create_dir_all(&journal)?;
        std::fs::File::open(runtime.config.data_dir())?.sync_all()?;
        let mut file = tempfile::NamedTempFile::new_in(&journal)?;
        let record = Record {
            catalog,
            directory,
            names,
        };
        file.write_all(&serde_json::to_vec(&record)?)?;
        file.as_file().sync_all()?;
        let path = journal.join(format!("{}.json", uuid::Uuid::new_v4()));
        file.persist_noclobber(&path)?;
        std::fs::File::open(&journal)?.sync_all()?;
        Ok(Self { path, record })
    }

    pub(crate) async fn cleanup(&self, runtime: &Runtime) {
        if let Err(error) = self.reconcile(runtime).await {
            tracing::warn!(journal = %self.path.display(), %error, "catalog publication cleanup deferred");
        }
    }

    /// Callers retain the catalog lock through publication, metadata commit and reconciliation.
    pub(crate) async fn reconcile(&self, runtime: &Runtime) -> anyhow::Result<()> {
        let configured = std::fs::canonicalize(self.record.catalog.directory(runtime))?;
        anyhow::ensure!(
            configured == self.record.directory,
            "catalog directory changed; publication recovery deferred"
        );
        let known: HashSet<String> = match self.record.catalog {
            Catalog::Assets => firemage_queries::all_file_asset_storage_names(&runtime.db)
                .await?
                .into_iter()
                .collect(),
            Catalog::Snapshots => firemage_queries::all_snapshots(&runtime.db)
                .await?
                .into_iter()
                .map(|row| format!("{}.fmsnap", row.id))
                .collect(),
        };
        let catalog = firemage_catalog_files::Directory::open(&configured, 0, u64::MAX)?;
        for name in &self.record.names {
            if known.contains(name) {
                continue;
            }
            if let Err(error) = catalog.remove(name)
                && !error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            {
                return Err(error);
            }
        }
        std::fs::remove_file(&self.path)?;
        std::fs::File::open(self.path.parent().expect("journal parent"))?.sync_all()?;
        Ok(())
    }
}

impl Runtime {
    /// Recover only this data directory's recorded publications, preserving unknown shared files.
    pub async fn recover_catalog_publications(&self) -> anyhow::Result<()> {
        let directory = self.config.data_dir().join("catalog-publications");
        let entries = match std::fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            if entry
                .path()
                .extension()
                .is_none_or(|extension| extension != "json")
            {
                continue;
            }
            let file = match std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(entry.path())
            {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            anyhow::ensure!(file.metadata()?.is_file(), "invalid publication journal");
            let mut bytes = Vec::new();
            file.take(16385).read_to_end(&mut bytes)?;
            anyhow::ensure!(bytes.len() <= 16384, "oversized publication journal");
            let record: Record = serde_json::from_slice(&bytes)?;
            anyhow::ensure!(
                !record.names.is_empty() && record.names.len() <= 2,
                "invalid publication filenames"
            );
            let publication = Publication {
                path: entry.path(),
                record,
            };
            let _guard = self.lock(publication.record.catalog.lock()).await;
            // A finishing in-flight task can remove its intent while recovery waits for its lock.
            if publication.path.exists() {
                publication.reconcile(self).await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/catalog_publication_tests.rs"]
mod tests;

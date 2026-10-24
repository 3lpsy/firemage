use crate::Baseline;
use crate::storage::{baseline_cap, read_json, write_json};
use crate::validation::validate;
use firemage_mount_types::{Limits, Revision};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

const MAX_BASELINES: usize = 1024;

/// One file per attachment keeps each sync's write and parse bounded by one baseline.
/// Memory holds only the sequence used to expire inactive attachments.
pub(crate) struct Baselines {
    directory: PathBuf,
    limits: Limits,
    summaries: BTreeMap<String, Summary>,
}

struct Summary {
    revision: Revision,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    id: String,
    baseline: Baseline,
}

impl Baselines {
    pub fn open(root: &Path, limits: &Limits) -> io::Result<Self> {
        let directory = root.join("baselines");
        std::fs::create_dir_all(&directory)?;
        let mut store = Self {
            directory,
            limits: limits.clone(),
            summaries: BTreeMap::new(),
        };
        for row in std::fs::read_dir(&store.directory)? {
            let path = row?.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "next")
            {
                std::fs::remove_file(&path)?;
                continue;
            }
            let stored: Stored = read_json(&path, baseline_cap(limits))?
                .ok_or_else(|| io::Error::other("mount baseline vanished"))?;
            if path != store.path(&stored.id) || store.summaries.len() >= MAX_BASELINES {
                return Err(io::Error::other("mount baseline store is inconsistent"));
            }
            validate(&stored.baseline.source, limits)?;
            validate(&stored.baseline.guest, limits)?;
            store
                .summaries
                .insert(stored.id, Summary::of(&stored.baseline));
        }
        Ok(store)
    }

    fn path(&self, id: &str) -> PathBuf {
        self.directory
            .join(format!("{}.json", hex::encode(Sha256::digest(id))))
    }

    pub fn get(&self, id: &str) -> io::Result<Option<Baseline>> {
        if !self.summaries.contains_key(id) {
            return Ok(None);
        }
        let stored: Stored = read_json(&self.path(id), baseline_cap(&self.limits))?
            .ok_or_else(|| io::Error::other("mount baseline missing"))?;
        if stored.id != id {
            return Err(io::Error::other("mount baseline identity mismatch"));
        }
        Ok(Some(stored.baseline))
    }

    pub fn put(&mut self, id: &str, baseline: Baseline) -> io::Result<()> {
        if !self.summaries.contains_key(id) && self.summaries.len() >= MAX_BASELINES {
            return Err(io::Error::other("mount attachment baseline limit reached"));
        }
        let summary = Summary::of(&baseline);
        let stored = Stored {
            id: id.into(),
            baseline,
        };
        write_json(&self.path(id), &stored, baseline_cap(&self.limits))?;
        self.summaries.insert(id.into(), summary);
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> io::Result<()> {
        if self.summaries.remove(id).is_none() {
            return Ok(());
        }
        match std::fs::remove_file(self.path(id)) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        std::fs::File::open(&self.directory)?.sync_all()
    }

    pub fn is_empty(&self) -> bool {
        self.summaries.is_empty()
    }

    pub fn ids(&self) -> impl Iterator<Item = &String> {
        self.summaries.keys()
    }

    /// Attachments whose last accepted revision is more than `window` behind `revision`.
    pub fn stale(&self, revision: Revision, window: u64) -> Vec<String> {
        self.summaries
            .iter()
            .filter(|(_, summary)| revision.saturating_sub(summary.revision) > window)
            .map(|(id, _)| id.clone())
            .collect()
    }
}

impl Summary {
    fn of(baseline: &Baseline) -> Self {
        Self {
            revision: baseline.revision,
        }
    }
}

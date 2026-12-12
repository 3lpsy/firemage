use super::types::*;
use crate::storage::{baseline_cap, journal_cap, read_json, write_encoded, write_json};
use firemage_mount_types::{Digest, Limits};
use sha2::{Digest as _, Sha256};
use std::{
    collections::BTreeMap,
    fs::{File, Metadata, OpenOptions},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

pub(crate) struct ProgressStore {
    pub(super) root: PathBuf,
    pub(super) limits: Limits,
    pub active: Option<ActiveProgress>,
    pub owners: BTreeMap<String, OwnerProgress>,
}
impl ProgressStore {
    pub(crate) fn active(&self) -> io::Result<&ActiveProgress> {
        self.active
            .as_ref()
            .ok_or_else(|| io::Error::other("no active mount progress"))
    }

    pub fn open(root: &Path, limits: &Limits) -> io::Result<Self> {
        let directory = root.join("progress");
        std::fs::create_dir_all(&directory)?;
        let mut store = Self {
            root: directory,
            limits: limits.clone(),
            active: None,
            owners: BTreeMap::new(),
        };
        for row in std::fs::read_dir(&store.root)? {
            let path = row?.path();
            if path
                .file_name()
                .is_some_and(|name| name == "active.json" || name == "active.log")
                || path.extension().is_some_and(|ext| ext == "next")
            {
                continue;
            }
            private(&path, store.owner_cap())?;
            let mut owner: OwnerProgress = read_json(&path, store.owner_cap())?
                .ok_or_else(|| io::Error::other("mount progress owner vanished"))?;
            if path != store.owner_path(&owner.attachment) || store.owners.len() >= 1024 {
                return Err(io::Error::other("inconsistent mount progress owners"));
            }
            super::validation::validate_owner(&owner, &store.limits)?;
            if let Some(operation) = owner.uncertain.take() {
                owner.uncertain_batch.push(operation);
            }
            store.owners.insert(owner.attachment.clone(), owner);
        }
        let path = store.root.join("active.json");
        if path.exists() {
            private(&path, store.plan_cap())?;
            let plan: ActivePlan = read_json(&path, store.plan_cap())?
                .ok_or_else(|| io::Error::other("mount active plan vanished"))?;
            super::validation::validate_plan(&plan, &store.limits)?;
            let digest =
                Sha256::digest(serde_json::to_vec(&plan).map_err(io::Error::other)?).into();
            let groups = super::group::Groups::new(&plan)?;
            let (events, bytes, cursor) = super::log::load(
                &store.root.join("active.log"),
                store.log_cap(),
                store.limits.max_frame_bytes,
                &plan,
                &groups,
            )?;
            let durable = events.len();
            store.active = Some(ActiveProgress {
                plan,
                digest,
                events,
                bytes,
                log: super::log::open(&store.root.join("active.log"), store.log_cap())?,
                groups,
                cursor,
                poisoned: false,
                failed_flush: false,
                durable,
                #[cfg(test)]
                barriers: 0,
                #[cfg(test)]
                fault: None,
            });
        } else if store.root.join("active.log").exists() {
            // The plan has already retired; a leftover log cannot refer to live effects.
            std::fs::remove_file(store.root.join("active.log"))?;
            File::open(&store.root)?.sync_all()?;
        }
        Ok(store)
    }
    pub fn plan_cap(&self) -> u64 {
        baseline_cap(&self.limits)
            .saturating_mul(2)
            .saturating_add(journal_cap(&self.limits))
    }
    pub fn log_cap(&self) -> u64 {
        self.plan_cap().saturating_mul(4)
    }
    pub fn owner_cap(&self) -> u64 {
        baseline_cap(&self.limits).saturating_add(self.log_cap())
    }
    pub fn start(&mut self, plan: ActivePlan) -> io::Result<()> {
        if self.active.is_some() {
            return Err(io::Error::other("mount progress is still active"));
        }
        super::validation::validate_plan(&plan, &self.limits)?;
        let encoded = serde_json::to_vec(&plan).map_err(io::Error::other)?;
        if encoded.len() as u64 > self.plan_cap() {
            return Err(io::Error::other("mount active plan exceeds limit"));
        }
        let groups =
            super::group::Groups::new_admitted(&plan, self.limits.max_frame_bytes, self.log_cap())?;
        let digest = Sha256::digest(&encoded).into();
        write_encoded(&self.root.join("active.json"), &encoded, self.plan_cap())?;
        let file = OpenOptions::new()
            .append(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(0x20000)
            .open(self.root.join("active.log"))?;
        file.sync_all()?;
        File::open(&self.root)?.sync_all()?;
        self.active = Some(ActiveProgress {
            groups,
            plan,
            digest,
            events: Vec::new(),
            bytes: 0,
            log: file,
            cursor: Default::default(),
            poisoned: false,
            failed_flush: false,
            durable: 0,
            #[cfg(test)]
            barriers: 0,
            #[cfg(test)]
            fault: None,
        });
        Ok(())
    }
    pub fn put_owner(&mut self, owner: OwnerProgress) -> io::Result<()> {
        super::validation::validate_owner(&owner, &self.limits)?;
        if !self.owners.contains_key(&owner.attachment) && self.owners.len() >= 1024 {
            return Err(io::Error::other("mount progress owner limit reached"));
        }
        write_json(
            &self.owner_path(&owner.attachment),
            &owner,
            self.owner_cap(),
        )?;
        self.owners.insert(owner.attachment.clone(), owner);
        Ok(())
    }
    pub fn remove_owner(&mut self, id: &str) -> io::Result<()> {
        if self.owners.remove(id).is_some() {
            std::fs::remove_file(self.owner_path(id))?;
            File::open(&self.root)?.sync_all()?;
        }
        Ok(())
    }
    pub fn clear(&mut self) -> io::Result<()> {
        if self.active.is_none() {
            return Ok(());
        }
        // Both stores already committed; retiring the plan makes an orphan log disposable.
        std::fs::remove_file(self.root.join("active.json"))?;
        File::open(&self.root)?.sync_all()?;
        std::fs::remove_file(self.root.join("active.log"))?;
        File::open(&self.root)?.sync_all()?;
        self.active = None;
        Ok(())
    }
    pub fn pins(&self) -> impl Iterator<Item = &Digest> {
        self.owners.values().flat_map(|owner| owner.pins.iter())
    }
    fn owner_path(&self, id: &str) -> PathBuf {
        self.root
            .join(format!("{}.json", hex::encode(Sha256::digest(id))))
    }
}
pub(super) fn private(path: &Path, cap: u64) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(0x20000)
        .open(path)?;
    ensure_private(&file, cap)?;
    Ok(file)
}
pub(super) fn ensure_private(file: &File, cap: u64) -> io::Result<Metadata> {
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.len() > cap
        || meta.permissions().mode() & 0o7777 != 0o600
    {
        return Err(io::Error::other("invalid private mount progress file"));
    }
    Ok(meta)
}

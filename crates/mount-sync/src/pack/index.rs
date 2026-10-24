use super::format::{self, Member, Pack, PackId};
use super::writer::Pending;
use firemage_mount_types::Digest;
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub(crate) struct PackStore {
    pub(super) root: PathBuf,
    pub(super) packs: BTreeMap<PackId, Pack>,
    pub(super) locations: BTreeMap<Digest, (PackId, Member)>,
    pub(super) pending: Option<Pending>,
    pub(super) limit: usize,
    pub(super) dirty: bool,
    pub(super) poisoned: bool,
    pub(super) maintenance: bool,
}

impl PackStore {
    pub(crate) fn open(root: &Path, max_entries: usize) -> io::Result<Self> {
        let mut store = Self {
            root: root.join("objects"),
            packs: BTreeMap::new(),
            locations: BTreeMap::new(),
            pending: None,
            limit: max_entries.saturating_mul(2).min(262144),
            dirty: false,
            poisoned: false,
            maintenance: false,
        };
        for row in std::fs::read_dir(&store.root)? {
            let row = row?;
            let name = row.file_name();
            let Some(name) = name.to_str() else { continue };
            if let Some(id) = parse_name(name, ".pack") {
                let mut file = private_file(&row.path())?;
                let pack = format::read(&mut file, id)?;
                store.insert(id, pack)?;
            } else if parse_name(name, ".next").is_some() {
                private_file(&row.path())?;
                if row.metadata()?.len() > format::MAX_PACK_BYTES {
                    return Err(format::invalid());
                }
                std::fs::remove_file(row.path())?;
                store.dirty = true;
            } else if name.starts_with("pack-") {
                return Err(format::invalid());
            } else if matches!(name, "_pack-maintenance.next" | "_pack-member.next") {
                let file = private_file(&row.path())?;
                let bound = if name == "_pack-member.next" {
                    format::MAX_SMALL
                } else {
                    super::maintenance_record::RECORD_MAX
                };
                if file.metadata()?.len() > bound {
                    return Err(format::invalid());
                }
                std::fs::remove_file(row.path())?;
                store.dirty = true;
            }
        }
        store.maintenance = super::maintenance_record::Record::read(
            &store.root.join(super::maintenance_record::RECORD_NAME),
        )?
        .is_some();
        Ok(store)
    }

    pub(super) fn insert(&mut self, id: PackId, pack: Pack) -> io::Result<()> {
        if self
            .locations
            .len()
            .checked_add(pack.members.len())
            .is_none_or(|count| count > self.limit)
            || self.packs.contains_key(&id)
            || pack
                .members
                .iter()
                .any(|member| self.locations.contains_key(&member.digest))
        {
            return Err(format::invalid());
        }
        for member in &pack.members {
            self.locations.insert(member.digest, (id, member.clone()));
        }
        self.packs.insert(id, pack);
        Ok(())
    }

    pub(crate) fn is_present(&self, digest: &Digest) -> bool {
        self.locations.contains_key(digest)
            || self
                .pending
                .as_ref()
                .is_some_and(|pending| pending.members.iter().any(|m| &m.digest == digest))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.packs.is_empty() && self.pending.is_none()
    }

    pub(crate) fn member_size(&self, digest: &Digest) -> Option<u64> {
        self.locations
            .get(digest)
            .map(|(_, member)| member.size)
            .or_else(|| {
                self.pending
                    .as_ref()?
                    .members
                    .iter()
                    .find(|member| &member.digest == digest)
                    .map(|member| member.size)
            })
    }

    pub(crate) fn is_admissible(&self, size: u64) -> bool {
        (1..=format::MAX_SMALL).contains(&size)
            && self.locations.len() + self.pending.as_ref().map_or(0, |p| p.members.len())
                < self.limit
            && !self.poisoned
    }

    pub(crate) fn is_dirty(&self) -> bool {
        self.dirty
    }
    pub(crate) fn is_maintenance_pending(&self) -> bool {
        self.maintenance
    }
    pub(crate) fn clear_dirty(&mut self) {
        self.dirty = false;
    }
    pub(crate) fn first_id(&self) -> Option<PackId> {
        self.packs.keys().next().copied()
    }
    pub(crate) fn digests(&self) -> impl Iterator<Item = &Digest> {
        self.locations.keys()
    }

    pub(super) fn path(&self, id: PackId, suffix: &str) -> PathBuf {
        self.root
            .join(format!("pack-v1-{}{suffix}", hex::encode(id)))
    }

    pub(super) fn remove_index(&mut self, id: PackId) -> io::Result<Pack> {
        let pack = self.packs.remove(&id).ok_or_else(format::invalid)?;
        for member in &pack.members {
            self.locations.remove(&member.digest);
        }
        Ok(pack)
    }
}

pub(super) fn parse_name(name: &str, suffix: &str) -> Option<PackId> {
    let value = name.strip_prefix("pack-v1-")?.strip_suffix(suffix)?;
    if value.len() != 32
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let mut id = [0; 16];
    hex::decode_to_slice(value, &mut id).ok()?;
    Some(id)
}

pub(super) fn private_file(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(0x20000 | 0x800)
        .open(path)?;
    let metadata = file.metadata()?;
    let parent = std::fs::symlink_metadata(path.parent().ok_or_else(format::invalid)?)?;
    if !metadata.is_file()
        || metadata.nlink() != 1
        || metadata.mode() & 0o7777 != 0o600
        || !parent.is_dir()
        || metadata.uid() != parent.uid()
    {
        return Err(format::invalid());
    }
    Ok(file)
}

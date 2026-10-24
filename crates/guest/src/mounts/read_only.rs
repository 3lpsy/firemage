use super::{
    mountinfo::Snapshot,
    topology::{Topology, mount_id},
};
use firemage_guest_control_protocol::Binding;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs::File, io, os::unix::fs::MetadataExt};

mod storage;
mod sys;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Views {
    boot: String,
    roots: BTreeMap<String, View>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct View {
    destination: String,
    backing: String,
    device: u64,
    inode: u64,
    original_mount: u64,
    backing_mount: u64,
    destination_mount: u64,
}

impl Views {
    pub(super) fn prepare(bindings: &[Binding]) -> io::Result<Self> {
        let wanted = bindings
            .iter()
            .filter(|binding| binding.config.attachment.is_guest_read_only())
            .map(|binding| {
                (
                    &binding.config.attachment.mount_id,
                    &binding.config.attachment.guest_path,
                )
            })
            .collect::<BTreeMap<_, _>>();
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?
            .trim()
            .to_owned();
        if let Some(views) = storage::load()? {
            if views.boot == boot {
                views.ensure_bindings(bindings)?;
                views.validate(&Snapshot::read()?)?;
                return Ok(views);
            }
            // A reboot removes mounts but persistent guest disks can retain /run files.
            let topology = Topology::read()?;
            topology.ensure_supported(&File::open("/")?)?;
            let mut roots = vec![];
            for path in wanted.values() {
                roots.push(topology.open(path)?);
            }
            topology.ensure_unchanged(&roots.iter().collect::<Vec<_>>())?;
            storage::retire(&views)?;
        }
        if wanted.is_empty() {
            return Ok(Self {
                boot,
                ..Default::default()
            });
        }
        crate::control::ensure_root()?;
        storage::ensure_directory()?;
        let topology = Topology::read()?;
        let roots = wanted
            .iter()
            .map(|(id, path)| Ok(((*id).clone(), (*path).clone(), topology.open(path)?)))
            .collect::<io::Result<Vec<_>>>()?;
        topology.ensure_unchanged(&roots.iter().map(|(_, _, root)| root).collect::<Vec<_>>())?;
        let mut views = Self {
            boot,
            ..Default::default()
        };
        for (id, destination, root) in roots {
            match sys::create(&destination, &root) {
                Ok(view) => {
                    views.roots.insert(id, view);
                }
                Err(error) => return Err(views.rollback(error)),
            }
        }
        if let Err(error) = Snapshot::read()
            .and_then(|snapshot| views.validate(&snapshot))
            .and_then(|_| storage::save(&views))
        {
            return Err(views.rollback(error));
        }
        Ok(views)
    }

    pub(super) fn ensure_bindings(&self, bindings: &[Binding]) -> io::Result<()> {
        let wanted = bindings
            .iter()
            .filter(|binding| binding.config.attachment.is_guest_read_only())
            .map(|binding| {
                (
                    &binding.config.attachment.mount_id,
                    &binding.config.attachment.guest_path,
                )
            })
            .collect::<BTreeMap<_, _>>();
        if wanted.iter().any(|(id, path)| {
            self.roots
                .get(*id)
                .is_none_or(|view| view.destination.as_str() != path.as_str())
        }) || bindings.iter().any(|binding| {
            let attachment = &binding.config.attachment;
            self.roots.get(&attachment.mount_id).is_some_and(|view| {
                !attachment.is_guest_read_only() || attachment.guest_path != view.destination
            }) || !attachment.is_guest_read_only()
                && self.roots.values().any(|view| {
                    let existing = std::path::Path::new(&view.destination);
                    let candidate = std::path::Path::new(&attachment.guest_path);
                    candidate.starts_with(existing) || existing.starts_with(candidate)
                })
        }) {
            return Err(io::Error::other(
                "Stop the VM before changing read-only guest mount views",
            ));
        }
        Ok(())
    }

    pub(super) fn root(&self, id: &str) -> io::Result<Option<File>> {
        self.roots
            .get(id)
            .map(|view| sys::open(&view.backing))
            .transpose()
    }

    pub(super) fn validate(&self, snapshot: &Snapshot) -> io::Result<BTreeMap<u64, u64>> {
        let mut allowed = BTreeMap::new();
        for view in self.roots.values() {
            let backing = sys::open(&view.backing)?;
            let destination = sys::open(&view.destination)?;
            if view.backing_mount == view.destination_mount
                || view.original_mount == view.backing_mount
                || view.original_mount == view.destination_mount
                || !storage::is_backing_path(&view.backing)
            {
                return Err(invalid());
            }
            for (directory, id, point, read_only) in [
                (&backing, view.backing_mount, &view.backing, false),
                (
                    &destination,
                    view.destination_mount,
                    &view.destination,
                    true,
                ),
            ] {
                let metadata = directory.metadata()?;
                let record = snapshot.records.get(&id).ok_or_else(invalid)?;
                if mount_id(directory)? != id
                    || metadata.dev() != view.device
                    || metadata.ino() != view.inode
                    || record.point != point.as_bytes()
                    || record.read_only != read_only
                    || allowed.insert(id, view.original_mount).is_some()
                {
                    return Err(invalid());
                }
            }
            let one = &snapshot.records[&view.backing_mount];
            let two = &snapshot.records[&view.destination_mount];
            let original = snapshot
                .records
                .get(&view.original_mount)
                .ok_or_else(invalid)?;
            if one.device != two.device || one.root != two.root || one.device != original.device {
                return Err(invalid());
            }
        }
        Ok(allowed)
    }

    fn rollback(&self, error: io::Error) -> io::Error {
        let mut failed = false;
        for view in self.roots.values().rev() {
            failed |= sys::remove(view).is_err();
        }
        if failed {
            io::Error::other(format!(
                "{error}; read-only mount cleanup could not be verified; restart the VM"
            ))
        } else {
            error
        }
    }
}

fn invalid() -> io::Error {
    io::Error::other("read-only guest mount identity or access changed; restart the VM")
}

#[cfg(test)]
#[path = "tests/read_only_tests.rs"]
mod tests;

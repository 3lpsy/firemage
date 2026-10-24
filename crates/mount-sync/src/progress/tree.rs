use firemage_mount_types::{Entry, EntryKind, Manifest, RelativePath};
use std::collections::{BTreeMap, BTreeSet};

/// Model proven effects with an inode-group index; ordinary replacements never scan the tree.
pub(super) struct MutationTree {
    pub manifest: Manifest,
    groups: BTreeMap<RelativePath, BTreeSet<RelativePath>>,
    topology: crate::SourceTopology,
}
impl MutationTree {
    pub fn new(manifest: Manifest) -> Self {
        Self::with_topology(manifest, crate::SourceTopology::Filesystem)
    }
    pub fn with_topology(manifest: Manifest, topology: crate::SourceTopology) -> Self {
        let mut groups = BTreeMap::<_, BTreeSet<_>>::new();
        for (path, entry) in &manifest {
            if let Some(leader) = &entry.hardlink {
                groups
                    .entry(leader.clone())
                    .or_insert_with(|| BTreeSet::from([leader.clone()]))
                    .insert(path.clone());
            }
        }
        Self {
            manifest,
            groups,
            topology,
        }
    }
    pub fn apply(&mut self, path: &RelativePath, entry: Option<Entry>) {
        if self.topology == crate::SourceTopology::Objects {
            self.apply_object(path, entry);
            return;
        }
        if let Some(old) = self
            .manifest
            .get(path)
            .filter(|old| matches!(old.kind, EntryKind::File { .. }))
            && let Some((leader, mut group)) = self
                .groups
                .remove_entry(old.hardlink.as_ref().unwrap_or(path))
        {
            group.remove(path);
            if !group.is_empty() {
                let next = if group.contains(&leader) {
                    leader.clone()
                } else {
                    group.first().unwrap().clone()
                };
                if next != leader {
                    for member in &group {
                        self.manifest.get_mut(member).unwrap().hardlink =
                            (member != &next).then(|| next.clone());
                    }
                }
                if group.len() > 1 {
                    self.groups.insert(next, group);
                }
            }
        }
        match entry {
            Some(entry) => {
                if let Some(leader) = &entry.hardlink {
                    self.groups
                        .entry(leader.clone())
                        .or_insert_with(|| BTreeSet::from([leader.clone()]))
                        .insert(path.clone());
                }
                self.manifest.insert(path.clone(), entry);
            }
            None => {
                self.manifest.remove(path);
            }
        }
    }

    fn apply_object(&mut self, path: &RelativePath, entry: Option<Entry>) {
        if let Some(leader) = self
            .manifest
            .get(path)
            .and_then(|old| old.hardlink.as_ref())
            && let Some(group) = self.groups.get_mut(leader)
        {
            group.remove(path);
        }
        if let Some(mut followers) = self.groups.remove(path) {
            followers.remove(path);
            followers.retain(|member| {
                let follower = self.manifest.get_mut(member).unwrap();
                let valid = entry.as_ref().is_some_and(|leader| {
                    leader.hardlink.is_none()
                        && leader.kind == follower.kind
                        && leader.mode == follower.mode
                        && leader.xattrs == follower.xattrs
                });
                if !valid {
                    follower.hardlink = None;
                }
                valid
            });
            if !followers.is_empty() {
                followers.insert(path.clone());
                self.groups.insert(path.clone(), followers);
            }
        }
        if let Some(entry) = entry {
            if let Some(leader) = &entry.hardlink {
                self.groups
                    .entry(leader.clone())
                    .or_insert_with(|| BTreeSet::from([leader.clone()]))
                    .insert(path.clone());
            }
            self.manifest.insert(path.clone(), entry);
        } else {
            self.manifest.remove(path);
        }
    }
}

#[cfg(test)]
#[path = "tests/tree_tests.rs"]
mod tests;

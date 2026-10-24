use crate::Coordinator;
use firemage_mount_types::{Manifest, RelativePath, ScanIssue, ScanIssueCode};
use std::{collections::BTreeSet, io};

#[derive(Default)]
pub(crate) struct Deferred {
    pub roots: BTreeSet<RelativePath>,
    pub issues: Vec<(crate::Side, ScanIssue)>,
}
impl Deferred {
    fn root(path: &RelativePath) -> RelativePath {
        RelativePath::new(
            path.as_bytes()
                .split(|byte| *byte == b'/')
                .next()
                .unwrap()
                .to_vec(),
        )
        .unwrap()
    }
    pub fn covers(&self, path: &RelativePath) -> bool {
        !self.roots.is_empty() && self.roots.contains(&Self::root(path))
    }
    pub fn insert(&mut self, side: crate::Side, path: &RelativePath) {
        self.roots.insert(Self::root(path));
        if self.issues.len() < 64 {
            self.issues.push((side, ScanIssue { path: path.clone(), code: ScanIssueCode::Changed,
                message: "File changed while copying. The affected path will be retried automatically on the next pass.".into() }));
        }
    }
    pub fn observe_scan(&mut self, endpoint: &dyn crate::Endpoint, limit: usize) -> io::Result<()> {
        firemage_mount_types::ensure_deferred_paths(
            endpoint.skipped(),
            endpoint.deferred_paths(),
            limit,
        )
        .map_err(io::Error::other)?;
        self.roots
            .extend(endpoint.deferred_paths().iter().map(Self::root));
        Ok(())
    }
    pub fn expand(&mut self, source: &Manifest, guest: &Manifest, limit: usize) -> io::Result<()> {
        self.expand_trees(&[source, guest], limit)
    }
    pub fn expand_trees(&mut self, trees: &[&Manifest], limit: usize) -> io::Result<()> {
        if self.roots.is_empty() {
            return Ok(());
        }
        let mut links: std::collections::BTreeMap<RelativePath, BTreeSet<RelativePath>> =
            Default::default();
        for (path, entry) in trees.iter().flat_map(|tree| tree.iter()) {
            if let Some(leader) = &entry.hardlink {
                let (path, leader) = (Self::root(path), Self::root(leader));
                if path != leader {
                    links
                        .entry(path.clone())
                        .or_default()
                        .insert(leader.clone());
                    links.entry(leader).or_default().insert(path);
                }
            }
        }
        let mut pending: std::collections::VecDeque<_> = self.roots.iter().cloned().collect();
        while let Some(root) = pending.pop_front() {
            if let Some(related) = links.get(&root) {
                for root in related {
                    if self.roots.insert(root.clone()) {
                        pending.push_back(root.clone());
                    }
                }
            }
            if self.roots.len() > limit {
                return Err(io::Error::other("mount deferred protection exceeds limits"));
            }
        }
        Ok(())
    }
}
impl Coordinator {
    pub(crate) fn matching_progress(
        &self,
        id: &str,
        identity: Option<&str>,
    ) -> Option<&crate::progress::OwnerProgress> {
        self.progress.owners.get(id).filter(|progress| {
            progress.source_identity == self.journal.source_identity
                && progress.guest_identity.as_deref() == identity
                && progress.generation == self.generations_for(id)
        })
    }
    pub fn deferred_issues(&self) -> &[(crate::Side, ScanIssue)] {
        &self.deferred.issues
    }
    pub fn is_deferred_path(&self, path: &RelativePath) -> bool {
        self.deferred.covers(path)
    }
    pub fn is_deferred(&self) -> bool {
        !self.deferred.roots.is_empty()
    }
    pub(crate) fn ensure_deferred_plan(
        &self,
        id: &str,
        source: &Manifest,
        guest: &Manifest,
        identity: Option<&str>,
    ) -> io::Result<()> {
        if self.deferred.roots.is_empty() {
            return Ok(());
        }
        let (mut source, mut guest) = (source.clone(), guest.clone());
        self.preserve_deferred_baseline(id, &mut source, &mut guest, identity)?;
        crate::validation::validate(&source, &self.limits)?;
        crate::validation::validate(&guest, &self.limits)
    }
    pub(crate) fn preserve_deferred_source_head(&self, source: &mut Manifest) {
        source.retain(|path, _| !self.deferred.covers(path));
        source.extend(
            self.journal
                .source_head
                .iter()
                .filter(|(path, _)| self.deferred.covers(path))
                .map(|(path, entry)| (path.clone(), entry.clone())),
        );
    }
    pub(crate) fn preserve_deferred_baseline(
        &self,
        id: &str,
        source: &mut Manifest,
        guest: &mut Manifest,
        identity: Option<&str>,
    ) -> io::Result<()> {
        if self.deferred.roots.is_empty() {
            return Ok(());
        }
        source.retain(|path, _| !self.deferred.covers(path));
        guest.retain(|path, _| !self.deferred.covers(path));
        if let Some(previous) = self.baselines.get(id)?.filter(|previous| {
            previous.guest_identity.as_deref() == identity
                && previous.binding_generation == self.generations_for(id)
        }) {
            source.extend(
                previous
                    .source
                    .into_iter()
                    .filter(|(path, _)| self.deferred.covers(path)),
            );
            guest.extend(
                previous
                    .guest
                    .into_iter()
                    .filter(|(path, _)| self.deferred.covers(path)),
            );
        }
        // Accepted partial writes are newer than the last complete attachment baseline.
        if let Some(progress) = self.matching_progress(id, identity) {
            for (tree, facts) in [(source, &progress.source), (guest, &progress.guest)] {
                for (path, entry) in facts.iter().filter(|(path, _)| self.deferred.covers(path)) {
                    match entry {
                        Some(entry) => {
                            tree.insert(path.clone(), entry.clone());
                        }
                        None => {
                            tree.remove(path);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

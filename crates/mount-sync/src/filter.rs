use crate::IgnoreRules;
use firemage_mount_types::{Entry, EntryKind, Manifest, RelativePath};
use std::{collections::BTreeSet, io};

pub struct FilterRules {
    include: IgnoreRules,
    exclude: IgnoreRules,
    patterns: Vec<Vec<u8>>,
}
impl Default for FilterRules {
    fn default() -> Self {
        Self::new(&firemage_mount_types::default_include_patterns(), &[])
            .expect("default mount filter")
    }
}
impl FilterRules {
    pub fn new(include: &[String], ignore: &[String]) -> io::Result<Self> {
        Ok(Self {
            include: IgnoreRules::for_includes(include)?,
            exclude: IgnoreRules::new(ignore)?,
            patterns: include
                .iter()
                .map(|p| p.trim_end_matches('/').as_bytes().to_vec())
                .collect(),
        })
    }
    pub fn is_selected_bytes(&self, path: &[u8]) -> bool {
        !self.exclude.is_ignored_bytes(path) && self.include.is_ignored_bytes(path)
    }
    pub fn is_ordered_ignore_required(&self) -> bool {
        self.exclude.is_ordered_ignore_required()
    }
    pub fn is_excluded_bytes(&self, path: &[u8]) -> bool {
        self.exclude.is_ignored_bytes(path)
    }
    pub fn is_excluded(&self, path: &RelativePath) -> bool {
        self.exclude.is_ignored(path)
    }
    pub fn is_selected(&self, path: &RelativePath) -> bool {
        !self.is_excluded(path) && self.include.is_ignored(path)
    }
    /// A directory may lead to an included descendant without selecting its other children.
    pub fn is_traversable(&self, path: &RelativePath) -> bool {
        if self.is_excluded(path) && !self.exclude.is_exception_parent(path.as_bytes()) {
            return false;
        }
        if self.is_selected(path) {
            return true;
        }
        let mut prefix = path.as_bytes().to_vec();
        prefix.push(b'/');
        self.patterns.iter().any(|pattern| {
            if !pattern.contains(&b'/') {
                return true;
            }
            let literal = &pattern[..pattern
                .iter()
                .position(|b| *b == b'*' || *b == b'?')
                .unwrap_or(pattern.len())];
            literal.starts_with(&prefix) || prefix.starts_with(literal)
        })
    }
    pub fn is_visible(&self, path: &RelativePath, entry: &Entry) -> bool {
        self.is_selected(path)
            || matches!(entry.kind, EntryKind::Directory) && self.is_traversable(path)
    }
    pub fn ensure_visible(&self, path: &RelativePath, entry: &Entry) -> io::Result<()> {
        if !self.is_visible(path, entry)
            || entry
                .hardlink
                .as_ref()
                .is_some_and(|target| !self.is_selected(target))
        {
            return Err(io::Error::other("path is excluded from this mount"));
        }
        Ok(())
    }
    pub fn ensure_selected(&self, path: &RelativePath) -> io::Result<()> {
        if !self.is_selected(path) {
            return Err(io::Error::other("path is excluded from this mount"));
        }
        Ok(())
    }
    /// Keep needed ancestors and protect directories containing files outside this selection.
    pub fn filter_manifest(
        &self,
        manifest: &mut Manifest,
        retained: &mut Vec<RelativePath>,
    ) -> io::Result<()> {
        let mut selected: BTreeSet<_> = manifest
            .iter()
            .filter(|(path, entry)| self.is_visible(path, entry))
            .map(|(path, _)| path.clone())
            .collect();
        for path in selected.clone() {
            for parent in ancestors(&path)? {
                selected.insert(parent);
            }
        }
        for (path, entry) in manifest.iter() {
            if !selected.contains(path) {
                retained.extend(ancestors(path)?);
                if matches!(entry.kind, EntryKind::Directory) {
                    retained.push(path.clone());
                }
            } else if !self.is_selected(path) && matches!(entry.kind, EntryKind::Directory) {
                retained.push(path.clone());
            }
        }
        if manifest.iter().any(|(path, entry)| {
            entry
                .hardlink
                .as_ref()
                .is_some_and(|leader| selected.contains(path) != selected.contains(leader))
        }) {
            return Err(io::Error::other(
                "mount filter selects only part of a hardlink group",
            ));
        }
        manifest.retain(|path, entry| selected.contains(path) && self.is_visible(path, entry));
        firemage_mount_types::ensure_manifest_links(manifest).map_err(io::Error::other)?;
        retained.sort();
        retained.dedup();
        Ok(())
    }
}
fn ancestors(path: &RelativePath) -> io::Result<Vec<RelativePath>> {
    path.as_bytes()
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'/')
        .map(|(at, _)| RelativePath::new(&path.as_bytes()[..at]).map_err(io::Error::other))
        .collect()
}

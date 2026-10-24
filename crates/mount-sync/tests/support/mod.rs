#![allow(dead_code)]
use firemage_mount_sync::Endpoint;
use firemage_mount_types::{Entry, EntryKind, Manifest, RelativePath};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{self, Read, Write};

/// In-memory endpoint for coordinator tests; `fail_reads` simulates a broken peer.
#[derive(Default)]
pub struct Memory {
    pub manifest: Manifest,
    pub contents: BTreeMap<RelativePath, Vec<u8>>,
    pub identity: Option<String>,
    pub fail_reads: bool,
    pub local: bool,
}

pub fn path(value: &str) -> RelativePath {
    RelativePath::new(value.as_bytes().to_vec()).unwrap()
}

pub fn file_entry(bytes: &[u8]) -> Entry {
    Entry {
        kind: EntryKind::File {
            size: bytes.len() as u64,
            digest: Sha256::digest(bytes).into(),
        },
        mode: 0o644,
        xattrs: BTreeMap::new(),
        hardlink: None,
        modified_ns: None,
    }
}

pub fn directory_entry() -> Entry {
    Entry {
        kind: EntryKind::Directory,
        mode: 0o755,
        xattrs: BTreeMap::new(),
        hardlink: None,
        modified_ns: None,
    }
}

impl Memory {
    pub fn with_identity(identity: &str) -> Self {
        Self {
            identity: Some(identity.into()),
            ..Self::default()
        }
    }
    pub fn file(mut self, name: &str, bytes: &[u8]) -> Self {
        self.write(name, bytes);
        self
    }
    pub fn write(&mut self, name: &str, bytes: &[u8]) {
        self.manifest.insert(path(name), file_entry(bytes));
        self.contents.insert(path(name), bytes.to_vec());
    }
    pub fn directory(mut self, name: &str) -> Self {
        self.manifest.insert(path(name), directory_entry());
        self
    }
    pub fn content(&self, name: &str) -> Option<&[u8]> {
        self.contents.get(&path(name)).map(Vec::as_slice)
    }
    pub fn has(&self, name: &str) -> bool {
        self.manifest.contains_key(&path(name))
    }
}

impl Endpoint for Memory {
    fn is_local(&self) -> bool {
        self.local
    }
    fn tree_identity(&self) -> Option<&str> {
        self.identity.as_deref()
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        Ok(self.manifest.clone())
    }
    fn read(
        &mut self,
        path: &RelativePath,
        expected: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        if self.fail_reads {
            return Err(io::Error::other("simulated read failure"));
        }
        if self.manifest.get(path) != Some(expected) {
            return Err(io::Error::other("stale read"));
        }
        output.write_all(&self.contents[path])
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        if self.manifest.get(path) != expected {
            return Err(io::Error::other("stale apply"));
        }
        let mut bytes = Vec::new();
        input.read_to_end(&mut bytes)?;
        if matches!(desired.kind, EntryKind::File { .. }) {
            self.contents.insert(path.clone(), bytes);
        } else {
            self.contents.remove(path);
        }
        self.manifest.insert(path.clone(), desired.clone());
        Ok(desired.clone())
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        if self.manifest.get(path) != Some(expected) {
            return Err(io::Error::other("stale remove"));
        }
        if matches!(expected.kind, EntryKind::Directory)
            && self
                .manifest
                .keys()
                .any(|other| other.is_descendant_of(path))
        {
            return Err(io::Error::other("directory not empty"));
        }
        self.manifest.remove(path);
        self.contents.remove(path);
        Ok(())
    }
}

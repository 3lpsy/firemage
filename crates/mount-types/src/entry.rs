use crate::RelativePath;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type Revision = u64;
pub type Manifest = BTreeMap<RelativePath, Entry>;
pub type Digest = [u8; 32];

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum EntryKind {
    File { size: u64, digest: Digest },
    Directory,
    Symlink { target: Vec<u8> },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub kind: EntryKind,
    pub mode: u32,
    #[serde(default)]
    pub xattrs: BTreeMap<String, Vec<u8>>,
    #[serde(default)]
    pub hardlink: Option<RelativePath>,
    #[serde(default)]
    pub modified_ns: Option<i64>,
}

impl Entry {
    pub fn is_content_equal(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.mode == other.mode
            && self.hardlink == other.hardlink
            && self.xattrs == other.xattrs
    }

    pub fn ensure_valid(&self, path: &RelativePath, max_file_bytes: u64) -> Result<(), String> {
        if self.mode & !0o777 != 0 {
            return Err("privileged file modes are forbidden".into());
        }
        if self.xattrs.len() > 32
            || self.xattrs.iter().any(|(name, _)| {
                !name.starts_with("user.") || name.len() > 255 || name.contains('\0')
            })
            || self.xattrs.values().map(Vec::len).sum::<usize>() > 8192
            || (matches!(self.kind, EntryKind::Symlink { .. }) && !self.xattrs.is_empty())
        {
            return Err("invalid mount extended attributes".into());
        }
        if let Some(target) = &self.hardlink
            && (!matches!(self.kind, EntryKind::File { .. }) || target == path)
        {
            return Err("invalid hardlink group target".into());
        }
        match &self.kind {
            EntryKind::File { size, .. } if *size > max_file_bytes => {
                Err("file exceeds mount size limit".into())
            }
            EntryKind::Symlink { target } => path.ensure_safe_link(target),
            _ => Ok(()),
        }
    }
}

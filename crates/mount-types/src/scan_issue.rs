use crate::RelativePath;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScanIssueCode {
    UnsupportedType,
    UnsafeLink,
    IncompleteHardlink,
    FileTooLarge,
    PathLimit,
    PermissionDenied,
    Changed,
    Unavailable,
}

/// A bounded diagnostic; skipped paths carry the complete, independent protection set.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanIssue {
    pub path: RelativePath,
    pub code: ScanIssueCode,
    pub message: String,
}

impl ScanIssue {
    pub fn ensure_valid(&self) -> Result<(), String> {
        if self.message.is_empty()
            || self.message.len() > 512
            || self.message.chars().any(char::is_control)
        {
            return Err(
                "mount scan issue message is empty, oversized or contains control characters"
                    .into(),
            );
        }
        Ok(())
    }
}

/// Deferred observations must fit the scan bound and have complete skipped-path protection.
pub fn ensure_deferred_paths(
    skipped: &[RelativePath],
    deferred: &[RelativePath],
    limit: usize,
) -> Result<(), String> {
    if skipped.len() > limit || deferred.len() > limit {
        return Err("mount deferred path count exceeds limit".into());
    }
    let skipped: std::collections::BTreeSet<_> =
        skipped.iter().map(RelativePath::as_bytes).collect();
    let mut seen = std::collections::BTreeSet::new();
    for path in deferred {
        let bytes = path.as_bytes();
        if !seen.insert(bytes)
            || !(skipped.contains(bytes)
                || bytes
                    .iter()
                    .enumerate()
                    .any(|(index, byte)| *byte == b'/' && skipped.contains(&bytes[..index])))
        {
            return Err("invalid mount deferred path protection".into());
        }
    }
    Ok(())
}

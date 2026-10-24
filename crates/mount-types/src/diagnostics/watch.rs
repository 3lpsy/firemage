use super::{IssueSide, RetainedMountIssue};
use crate::{RelativePath, ScanIssueCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountIssueIdentity {
    pub side: IssueSide,
    pub path: RelativePath,
    pub code: ScanIssueCode,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountIssueWatch {
    pub issues: Vec<MountIssueIdentity>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountIssueResolution {
    pub watch_id: String,
    pub resolved_mask: u32,
    pub all_clear: bool,
}

impl MountIssueWatch {
    pub fn ensure_valid(&self) -> Result<(), String> {
        if self.issues.len() > 32
            || self
                .issues
                .iter()
                .enumerate()
                .any(|(index, issue)| self.issues[..index].contains(issue))
            || serde_json::to_vec(self)
                .map_err(|error| error.to_string())?
                .len()
                > 64 * 1024
        {
            return Err("invalid mount diagnostic watch".into());
        }
        Ok(())
    }
    pub fn from_retained(retained: &[RetainedMountIssue]) -> Self {
        let mut watch = Self::default();
        let mut encoded = b"{\"issues\":[]}".len();
        for issue in retained
            .iter()
            .filter(|issue| issue.resolved_at_ms.is_none())
        {
            if let Some(identity) = issue.issue.identity()
                && !watch.issues.contains(&identity)
            {
                let Ok(bytes) = serde_json::to_vec(&identity) else {
                    break;
                };
                let added = bytes.len() + usize::from(!watch.issues.is_empty());
                if watch.issues.len() == 32 || encoded.saturating_add(added) > 64 * 1024 {
                    break;
                }
                encoded += added;
                watch.issues.push(identity);
            }
        }
        watch
    }
    pub fn digest(&self) -> String {
        let mut digest = Sha256::new();
        digest.update(b"firemage-diagnostic-watch-v1");
        for issue in &self.issues {
            digest.update([issue.side as u8, issue.code as u8]);
            digest.update((issue.path.as_bytes().len() as u64).to_be_bytes());
            digest.update(issue.path.as_bytes());
        }
        hex::encode(digest.finalize())
    }
}

impl MountIssueResolution {
    pub fn is_for(&self, watch: &MountIssueWatch) -> bool {
        self.watch_id == watch.digest()
            && (watch.issues.len() == 32 || self.resolved_mask >> watch.issues.len() == 0)
    }
}

pub(super) fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Old display strings are addressable only when their complete byte spelling is provable.
pub(super) fn legacy_path(display: &str) -> Option<RelativePath> {
    if display.len() > 256 || display.ends_with("...") || !display.is_ascii() {
        return None;
    }
    let mut input = display.bytes();
    let mut bytes = Vec::new();
    while let Some(byte) = input.next() {
        bytes.push(if byte != b'\\' {
            byte
        } else {
            match input.next()? {
                b't' => b'\t',
                b'n' => b'\n',
                b'r' => b'\r',
                b'\\' => b'\\',
                b'\'' => b'\'',
                b'"' => b'"',
                b'x' => {
                    let hex = [input.next()?, input.next()?];
                    *hex::decode(hex).ok()?.first()?
                }
                _ => return None,
            }
        });
    }
    let path = RelativePath::new(bytes).ok()?;
    (path.to_string() == display).then_some(path)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

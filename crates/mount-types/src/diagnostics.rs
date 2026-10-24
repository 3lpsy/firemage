use crate::{RelativePath, ScanIssueCode, SyncActivity};
use serde::{Deserialize, Serialize};

mod watch;
pub use watch::{MountIssueIdentity, MountIssueResolution, MountIssueWatch};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IssueSide {
    Source,
    Guest,
}

/// Display-only sample. Endpoint skipped paths remain the complete safety boundary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountFileIssue {
    pub side: IssueSide,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_path: Option<RelativePath>,
    pub code: ScanIssueCode,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountDiagnosticSnapshot {
    pub observed_at_ms: u64,
    pub activity: Option<SyncActivity>,
    pub error: Option<String>,
    pub issues: Vec<MountFileIssue>,
    pub issues_truncated: bool,
    /// Only a successful full pass may resolve earlier file issues.
    pub scan_complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watched_issue_set: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue_resolution: Option<MountIssueResolution>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedMountIssue {
    pub issue: MountFileIssue,
    pub first_seen_ms: u64,
    pub last_seen_ms: u64,
    pub resolved_at_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountDiagnostics {
    pub mount_id: String,
    pub current: MountDiagnosticSnapshot,
    pub retained: Vec<RetainedMountIssue>,
    pub retained_truncated: bool,
}

impl MountDiagnosticSnapshot {
    pub fn ensure_valid(&self) -> Result<(), String> {
        let bounded =
            |text: &str, limit| text.len() <= limit && !text.chars().any(char::is_control);
        if self.issues.len() > 4
            || self
                .error
                .as_ref()
                .is_some_and(|error| !bounded(error, 2048))
            || self
                .issues
                .iter()
                .any(|issue| issue.ensure_valid().is_err())
            || self
                .watched_issue_set
                .as_ref()
                .is_some_and(|id| !watch::is_digest(id))
            || self
                .issue_resolution
                .as_ref()
                .is_some_and(|proof| !watch::is_digest(&proof.watch_id))
        {
            return Err("invalid mount diagnostic snapshot".into());
        }
        Ok(())
    }
}

impl MountFileIssue {
    pub fn display_path(path: &RelativePath) -> String {
        let display = path.to_string();
        if display.len() > 256 {
            format!("{}...", &display[..253])
        } else {
            display
        }
    }
    pub fn ensure_valid(&self) -> Result<(), String> {
        if self.path.len() > 256
            || self.message.len() > 256
            || self
                .path
                .chars()
                .chain(self.message.chars())
                .any(char::is_control)
            || self
                .full_path
                .as_ref()
                .is_some_and(|path| Self::display_path(path) != self.path)
        {
            return Err("invalid mount file issue".into());
        }
        Ok(())
    }
    pub fn identity(&self) -> Option<MountIssueIdentity> {
        Some(MountIssueIdentity {
            side: self.side,
            code: self.code,
            path: self
                .full_path
                .clone()
                .or_else(|| watch::legacy_path(&self.path))?,
        })
    }
    pub fn is_same_issue(&self, other: &Self) -> bool {
        match (self.identity(), other.identity()) {
            (Some(left), Some(right)) => left == right,
            (None, None) => {
                self.side == other.side && self.path == other.path && self.code == other.code
            }
            _ => false,
        }
    }
}
